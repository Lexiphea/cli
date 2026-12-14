//! Wallpapers, ported from the Python CLI's `utils/wallpaper.py` and `subcommands/wallpaper.py`.

use crate::scheme::{Ctx, Effect, Scheme, Stop, Thumbnail, fail};
use crate::util::{atomic_write, dumps, hash_bytes, hash_file, hash_file_cached, hypr_json, rand_below};
use image::{DynamicImage, GenericImageView, ImageFormat, ImageReader, Pixel, RgbImage};
use jpeg_encoder::{ChromaSubsamplingMethod, ColorType, Encoder, SamplingFactor};
use material_colors::color::Rgb;
use material_colors::hct::Hct;
use serde_json::{Map, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const IMAGE_EXT: [&str; 7] = ["jpg", "jpeg", "png", "webp", "tif", "tiff", "gif"];
const VIDEO_EXT: [&str; 5] = ["mp4", "mkv", "webm", "mov", "avi"];

fn has_ext(p: &Path, exts: &[&str]) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.iter().any(|&x| e.eq_ignore_ascii_case(x)))
}

fn is_video(p: &Path) -> bool {
    has_ext(p, &VIDEO_EXT)
}

fn has_valid_ext(p: &Path) -> bool {
    has_ext(p, &IMAGE_EXT) || has_ext(p, &VIDEO_EXT)
}

fn is_valid(p: &Path) -> bool {
    has_valid_ext(p) && p.is_file()
}

fn not_valid(wall: &Path) -> Stop {
    fail(format!("\"{}\" is not a valid image or video", wall.display()))
}

/// Cached wallpaper metadata returned by [`fill_cache`], carrying any in-memory thumbnail/smart
/// result from a cold fill so callers don't immediately re-read and re-decode `thumbnail.jpg`.
struct CachedWall {
    thumb: Thumbnail,
    smart: (String, String),
}

/// The wallpaper's cache dir, holding its thumbnail and smart.json, filling in whatever is missing.
fn cache_dir(ctx: &Ctx, wall: &Path) -> Result<CachedWall, Stop> {
    hash_file_cached(&ctx.p.c_cache.join("hashes"), wall, || hash_file(wall))
        .and_then(|hash| fill_cache(&ctx.p.c_cache.join("wallpapers").join(hash), wall))
        .map_err(|e| fail(format!("cannot cache {}: {e}", wall.display())))
}

fn fill_cache(cache: &Path, wall: &Path) -> io::Result<CachedWall> {
    let thumb = cache.join("thumbnail.jpg");
    let mut encoded_jpg = None;
    let mut thumb_hash = None;
    if !thumb.exists() {
        // As Pillow saves it: quality 75, chroma averaged over 2x2 blocks (4:2:0). That averaging
        // shifts the best colour on some wallpapers, so it matters for matching Python's picks.
        let small = if is_video(wall) {
            let (w, h, thumb_img) = video_thumbnail(wall)?;
            atomic_write(&cache.join("size.txt"), format!("{w} {h}"))?;
            thumb_img
        } else {
            thumbnail(decode(wall)?)
        };
        let mut jpg = Vec::new();
        let mut enc = Encoder::new(&mut jpg, 75);
        enc.set_sampling_factor(SamplingFactor::R_4_2_0);
        enc.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
        let size = |n: u32| u16::try_from(n).map_err(io::Error::other);
        enc.encode(&small, size(small.width())?, size(small.height())?, ColorType::Rgb).map_err(io::Error::other)?;
        atomic_write(&thumb, &jpg)?;
        thumb_hash = Some(hash_bytes(&jpg));
        encoded_jpg = Some(jpg);
    }
    let mut thumb_rgb = None;
    let smart_pair = if let Some(pair) = smart_opts(cache) {
        pair
    } else {
        let rgb = match &encoded_jpg {
            Some(jpg) => {
                image::load_from_memory_with_format(jpg, ImageFormat::Jpeg).map_err(io::Error::other)?.into_rgb8()
            }
            None => decode(&thumb)?.into_rgb8(),
        };
        let (variant, mode) = smart(&rgb);
        let mut m = Map::new();
        m.insert("variant".into(), variant.into());
        m.insert("mode".into(), mode.into());
        atomic_write(&cache.join("smart.json"), dumps(&Value::Object(m)))?;
        thumb_rgb = Some(rgb);
        (mode.to_owned(), variant.to_owned())
    };
    Ok(CachedWall { thumb: Thumbnail { path: thumb, rgb: thumb_rgb, hash: thumb_hash }, smart: smart_pair })
}

fn decode(p: &Path) -> io::Result<DynamicImage> {
    ImageReader::open(p)?.with_guessed_format()?.decode().map_err(io::Error::other)
}

/// Parse a binary PPM (`P6`) header in place, returning `(width, height, rgb_bytes)`.
fn parse_ppm_p6(buf: &[u8]) -> io::Result<(u32, u32, &[u8])> {
    let mut i = 0;
    let next_tok = |i: &mut usize| -> Option<&[u8]> {
        loop {
            while *i < buf.len() && buf[*i].is_ascii_whitespace() {
                *i += 1;
            }
            if *i < buf.len() && buf[*i] == b'#' {
                while *i < buf.len() && buf[*i] != b'\n' {
                    *i += 1;
                }
            } else {
                break;
            }
        }
        let start = *i;
        while *i < buf.len() && !buf[*i].is_ascii_whitespace() && buf[*i] != b'#' {
            *i += 1;
        }
        (*i > start).then_some(&buf[start..*i])
    };
    let parse_u32 = |t: Option<&[u8]>| -> io::Result<u32> {
        t.and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| io::Error::other("invalid PPM header"))
    };
    if next_tok(&mut i) != Some(b"P6") {
        return Err(io::Error::other("expected P6 PPM from ffmpeg"));
    }
    let w = parse_u32(next_tok(&mut i))?;
    let h = parse_u32(next_tok(&mut i))?;
    let maxval = parse_u32(next_tok(&mut i))?;
    if maxval != 255 || i >= buf.len() || !buf[i].is_ascii_whitespace() {
        return Err(io::Error::other("unsupported PPM format"));
    }
    i += 1;
    let pixels = &buf[i..];
    let needed = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(3));
    if needed.is_none_or(|n| pixels.len() < n) {
        return Err(io::Error::other("truncated PPM payload"));
    }
    Ok((w, h, pixels))
}

/// A video's first frame, piped from ffmpeg as PPM and downsampled straight from stdout without
/// copying the full frame.
fn video_thumbnail(wall: &Path) -> io::Result<(u32, u32, RgbImage)> {
    // A single AVC track in an MP4 describes its decoder in the container.
    // Skip probing later frames, but retry normally if ffmpeg needs more information.
    if has_ext(wall, &["mp4", "mov"])
        && mp4_video(wall).is_some_and(|v| v.avc)
        && let Ok(frame) = decode_frame(wall, true)
    {
        return Ok(frame);
    }
    decode_frame(wall, false)
}

fn decode_frame(wall: &Path, quick: bool) -> io::Result<(u32, u32, RgbImage)> {
    let mut cmd = Command::new("ffmpeg");
    if quick {
        cmd.arg("-nofind_stream_info").stderr(Stdio::null());
    } else {
        cmd.stderr(Stdio::inherit());
    }
    let o = cmd
        // One decoder thread: the multi-threaded default decodes frames past the first
        .args(["-loglevel", "error", "-threads", "1", "-i"])
        .arg(wall)
        .args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "ppm", "-"])
        .stdin(Stdio::null())
        .output()?;
    if !o.status.success() {
        return Err(io::Error::other("ffmpeg failed"));
    }
    let (w, h, pixels) = parse_ppm_p6(&o.stdout)?;
    Ok((w, h, thumbnail_raw(w, h, 3, pixels)))
}

/// Pillow's `thumbnail((128, 128), NEAREST)` target dimensions, or `None` if already small enough.
fn thumb_dims(w: u32, h: u32) -> Option<(u32, u32)> {
    const MAX: f64 = 128.0;
    if f64::from(w) <= MAX && f64::from(h) <= MAX {
        return None;
    }
    let aspect = f64::from(w) / f64::from(h);
    // The floor or ceiling of `n` whose ratio is closer to the aspect (the floor on a tie), at least 1
    let round = |n: f64, off: &dyn Fn(f64) -> f64| {
        (if off(n.ceil()) < off(n.floor()) { n.ceil() } else { n.floor() }).max(1.0) as u32
    };
    let (tw, th) = if aspect <= 1.0 {
        (round(MAX * aspect, &|n| (aspect - n / MAX).abs()), MAX as u32)
    } else {
        (MAX as u32, round(MAX / aspect, &|n| if n == 0.0 { 0.0 } else { (aspect - MAX / n).abs() }))
    };
    ((tw, th) != (w, h)).then_some((tw, th))
}

/// ImagingScaleAffine: positions start half a step in and accumulate step by step.
fn sample_positions(from: u32, to: u32) -> Vec<u32> {
    let step = f64::from(from) / f64::from(to);
    let mut pos = step * 0.5;
    (0..to)
        .map(|_| {
            let p = pos as u32;
            pos += step;
            p
        })
        .collect()
}

/// Nearest-neighbour thumbnail directly from raw packed RGB (`stride = 3`) or RGBA (`stride = 4`) bytes.
fn thumbnail_raw(w: u32, h: u32, stride: usize, raw: &[u8]) -> RgbImage {
    let Some((tw, th)) = thumb_dims(w, h) else {
        if stride == 3 {
            return RgbImage::from_raw(w, h, raw[..(w as usize * h as usize * 3)].to_vec()).expect("valid rgb");
        }
        let mut out = Vec::with_capacity(w as usize * h as usize * 3);
        for px in raw.chunks_exact(stride) {
            out.extend_from_slice(&px[..3]);
        }
        return RgbImage::from_raw(w, h, out).expect("valid rgb");
    };
    let (xs, ys) = (sample_positions(w, tw), sample_positions(h, th));
    let row_bytes = w as usize * stride;
    let mut out = Vec::with_capacity(tw as usize * th as usize * 3);
    for &y in &ys {
        let row = &raw[y as usize * row_bytes..];
        for &x in &xs {
            let off = x as usize * stride;
            out.extend_from_slice(&row[off..off + 3]);
        }
    }
    RgbImage::from_raw(tw, th, out).expect("valid rgb")
}

/// Pillow's `thumbnail((128, 128), NEAREST)`: fit in 128x128 keeping the aspect ratio, taking the
/// nearest source pixel with Pillow's exact sampling positions. Samples the decoded image as is, since
/// converting all of a 4K image to RGB first costs more than the sampling.
fn thumbnail(img: DynamicImage) -> RgbImage {
    let (w, h) = img.dimensions();
    match &img {
        DynamicImage::ImageRgb8(b) => return thumbnail_raw(w, h, 3, b.as_raw()),
        DynamicImage::ImageRgba8(b) => return thumbnail_raw(w, h, 4, b.as_raw()),
        _ => {}
    }
    let Some((tw, th)) = thumb_dims(w, h) else {
        return img.into_rgb8();
    };
    let (xs, ys) = (sample_positions(w, tw), sample_positions(h, th));
    RgbImage::from_fn(tw, th, |x, y| img.get_pixel(xs[x as usize], ys[y as usize]).to_rgb())
}

/// `get_smart_opts`: (variant, mode). The variant follows how colourful the thumbnail is; the mode
/// whether its average colour is light.
fn smart(img: &RgbImage) -> (&'static str, &'static str) {
    let n = f64::from(img.width() * img.height());
    let (mut sum_rg, mut sum_rg2, mut sum_yb, mut sum_yb2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut sum = [0u64; 3];
    for p in img.pixels() {
        let [r, g, b] = p.0;
        sum[0] += u64::from(r);
        sum[1] += u64::from(g);
        sum[2] += u64::from(b);
        let (rf, gf, bf) = (f64::from(r), f64::from(g), f64::from(b));
        let rg = (rf - gf).abs();
        let yb = (0.5 * (rf + gf) - bf).abs();
        sum_rg += rg;
        sum_rg2 += rg * rg;
        sum_yb += yb;
        sum_yb2 += yb * yb;
    }
    let (mean_rg, mean_yb) = (sum_rg / n, sum_yb / n);
    let std_rg = (sum_rg2 / n - mean_rg.powi(2)).max(0.0).sqrt();
    let std_yb = (sum_yb2 / n - mean_yb.powi(2)).max(0.0).sqrt();
    let colourfulness = std_rg.hypot(std_yb) + 0.3 * mean_rg.hypot(mean_yb);
    let variant = match colourfulness {
        c if c < 10.0 => "neutral",
        c if c < 20.0 => "content",
        _ => "tonalspot",
    };
    let [r, g, b] = sum.map(|s| (s as f64 / n).round() as u8);
    let mode = if Hct::new(Rgb::new(r, g, b)).get_tone() > 60.0 { "light" } else { "dark" };
    (variant, mode)
}

/// `get_smart_opts` from smart.json: (mode, variant).
fn smart_opts(cache: &Path) -> Option<(String, String)> {
    let v: Value = serde_json::from_slice(&fs::read(cache.join("smart.json")).ok()?).ok()?;
    Some((v["mode"].as_str()?.to_owned(), v["variant"].as_str()?.to_owned()))
}

/// A preview reads the scheme snapshot without changing the current thumbnail.
fn preview(ctx: &Ctx, wall: &str, no_smart: bool) -> Result<String, Stop> {
    let wall = Path::new(wall);
    if !is_valid(wall) {
        return Err(not_valid(wall));
    }
    let cached = cache_dir(ctx, wall)?;
    let cur = ctx.cur();
    let (mode, variant) = if no_smart { (cur.mode.clone(), cur.variant.clone()) } else { cached.smart };
    let flavour = cur.flavour.clone();
    let colours = ctx.image_colours(&cached.thumb, &variant, &flavour, &mode)?;
    Ok(Scheme { name: "dynamic".into(), flavour, mode, variant, colours, notify: false }.to_json())
}

/// `wallpaper -p`: one JSON line per input, in argument order.
pub fn print_colours(ctx: &mut Ctx, first: &str, more: &[String], no_smart: bool) -> Result<(), Stop> {
    ctx.load_scheme()?;
    if more.is_empty() {
        ctx.print(preview(ctx, first, no_smart)?);
        return Ok(());
    }

    // Bound simultaneous full-resolution decodes. Workers share the same
    // read-only scheme and claim the next path as soon as they finish a file.
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(4).min(more.len() + 1);
    let paths = std::iter::once(first).chain(more.iter().map(String::as_str));
    let mut results: Vec<_> = paths.clone().map(|_| None).collect();
    let jobs = std::sync::Mutex::new(Some(paths.zip(&mut results)));
    let work = || loop {
        let Some((path, slot)) = jobs.lock().unwrap().as_mut().and_then(Iterator::next) else { break };
        let result = preview(ctx, path, no_smart);
        let failed = result.is_err();
        *slot = Some(result);
        if failed {
            // Earlier paths are already running. Let them finish, then report errors in input order.
            *jobs.lock().unwrap() = None;
            break;
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            scope.spawn(work);
        }
        work();
    });
    for result in results.into_iter().flatten() {
        ctx.print(result?);
    }
    Ok(())
}

/// What `set_wallpaper` leaves for after the effects: the post hook needs these.
pub struct WallSet {
    pub wall: String,
    pub thumb: String,
}

/// `set_wallpaper`, up to (not including) `apply_colours`.
pub fn set(ctx: &mut Ctx, wall: &Path, no_smart: bool) -> Result<WallSet, Stop> {
    set_with_cache(ctx, wall, no_smart, None)
}

fn set_with_cache(ctx: &mut Ctx, wall: &Path, no_smart: bool, pre_cached: Option<CachedWall>) -> Result<WallSet, Stop> {
    // Path.resolve(): a path that doesn't resolve isn't a valid wallpaper either
    let wall = fs::canonicalize(wall).map_err(|_| not_valid(wall))?;
    if !is_valid(&wall) {
        return Err(not_valid(&wall));
    }
    let wall_str = wall.to_str().ok_or_else(|| fail(format!("{} is not UTF-8", wall.display())))?.to_owned();
    let cached = match pre_cached {
        Some(c) => c,
        None => cache_dir(ctx, &wall)?,
    };
    let dir = ctx.p.wall_dir();
    ctx.effects.push(Effect::Text(dir.join("path.txt"), wall_str.clone()));
    ctx.effects.push(Effect::Link(dir.join("current"), wall.clone()));
    ctx.effects.push(Effect::Link(dir.join("thumbnail.jpg"), cached.thumb.path.clone()));
    ctx.thumb = cached.thumb;

    ctx.load_scheme()?;
    if ctx.cur().name == "dynamic" && !no_smart {
        let (mode, variant) = cached.smart;
        ctx.set_mode(&mode)?;
        ctx.set_variant(&variant)?;
    }
    ctx.update()?;
    Ok(WallSet { wall: wall_str, thumb: ctx.thumb.path.to_string_lossy().into_owned() })
}

struct Mp4Video {
    width: u16,
    height: u16,
    avc: bool,
}

/// Inspect only the track types and sample descriptions. Leave ambiguous files (including
/// multiple video tracks or changing resolutions) to ffmpeg, which selects the actual frame.
fn mp4_video(wall: &Path) -> Option<Mp4Video> {
    use mp4box::registry::{HdlrDecoder, StsdDecoder};
    use mp4box::{BoxKey, FourCC, Registry, StructuredData, get_boxes_with_registry};

    let mut file = fs::File::open(wall).ok()?;
    let len = file.metadata().ok()?.len();
    let registry = Registry::new()
        .with_decoder(BoxKey::FourCC(FourCC(*b"hdlr")), "hdlr", Box::new(HdlrDecoder))
        .with_decoder(BoxKey::FourCC(FourCC(*b"stsd")), "stsd", Box::new(StsdDecoder));
    let boxes = get_boxes_with_registry(&mut file, len, true, &registry).ok()?;
    fn child<'a>(parent: &'a mp4box::Box, name: &str) -> Option<&'a mp4box::Box> {
        parent.children.as_ref()?.iter().find(|b| b.typ == name)
    }
    let movie = boxes.iter().find(|b| b.typ == "moov")?;
    let mut video = None;
    for track in movie.children.as_ref()?.iter().filter(|b| b.typ == "trak") {
        let media = child(track, "mdia")?;
        let StructuredData::HandlerReference(handler) = child(media, "hdlr")?.structured_data.as_ref()? else {
            return None;
        };
        if handler.handler_type != "vide" {
            continue;
        }
        let table = child(child(media, "minf")?, "stbl")?;
        let StructuredData::SampleDescription(desc) = child(table, "stsd")?.structured_data.as_ref()? else {
            return None;
        };
        let [entry] = desc.entries.as_slice() else { return None };
        let (w, h) = (entry.width?, entry.height?);
        if video.is_some() || desc.entry_count != 1 || w == 0 || h == 0 {
            return None;
        }
        video = Some(Mp4Video { width: w, height: h, avc: entry.codec == "avc1" });
    }
    video
}

/// `get_size` for the size filter. None means Python's check_wall would return False.
/// For videos, also returns the [`CachedWall`] so `wallpaper -r` doesn't fill the cache twice.
fn size(cache: &Path, wall: &Path, min_w: f64, min_h: f64) -> Option<(i64, i64, Option<CachedWall>)> {
    if !is_video(wall) {
        return imagesize::size(wall).ok().map(|s| (s.width as i64, s.height as i64, None));
    }
    // A video's size is saved with its thumbnail. Both come from its first frame, which a video
    // that fits needs anyway.
    let hash = hash_file_cached(&cache.join("hashes"), wall, || {
        // A rotation tag can swap the axes. Only skip if neither orientation could fit.
        let fits = |w: u16, h: u16| f64::from(w) >= min_w && f64::from(h) >= min_h;
        if has_ext(wall, &["mp4", "mov"])
            && let Some(Mp4Video { width: w, height: h, .. }) = mp4_video(wall)
            && !fits(w, h)
            && !fits(h, w)
        {
            return Err(io::Error::other("video too small"));
        }
        hash_file(wall)
    })
    .ok()?;
    let dir = cache.join("wallpapers").join(hash);
    let cached = fill_cache(&dir, wall).ok()?;
    // Older thumbnails can lack size.txt. Only the random size filter needs
    // that data, so repair it here and keep the existing thumbnail and colours.
    let size_txt = dir.join("size.txt");
    let dimensions = fs::read_to_string(&size_txt).ok().and_then(|text| {
        let (w, h) = text.split_once(' ')?;
        Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
    });
    let (w, h) = match dimensions {
        Some((w, h)) if w > 0 && h > 0 => (w, h),
        _ => {
            let (w, h, _) = video_thumbnail(wall).ok()?;
            atomic_write(&size_txt, format!("{w} {h}")).ok()?;
            (w, h)
        }
    };
    Some((i64::from(w), i64::from(h), Some(cached)))
}

/// `directory.rglob("*")` filtered by `is_valid_wallpaper`: symlinked files count, symlinked dirs aren't entered.
fn find_walls(dir: &Path, walls: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else {
            continue;
        };
        let p = e.path();
        if ft.is_dir() {
            find_walls(&p, walls);
        } else if has_valid_ext(&p) && (ft.is_file() || (ft.is_symlink() && p.is_file())) {
            walls.push(p);
        }
    }
}

pub struct RandomArgs<'a> {
    pub dir: &'a str,
    pub no_filter: bool,
    /// Minimum share of the smallest monitor's size
    pub threshold: f64,
    pub no_smart: bool,
}

/// `set_random`, up to `apply_colours`.
pub fn random(ctx: &mut Ctx, a: &RandomArgs) -> Result<WallSet, Stop> {
    let dir = Path::new(a.dir);
    let mut walls = Vec::new();
    // The smallest size that passes the filter
    let mut min = None;
    if dir.is_dir() {
        find_walls(dir, &mut walls);
        if !a.no_filter {
            let no_size = |e: String| {
                fail(format!("cannot get the monitor size from Hyprland ({e}); use -n to skip the size filter"))
            };
            let monitors = hypr_json("monitors").map_err(|e| no_size(e.to_string()))?;
            let dim = |k: &str| -> Result<i64, Stop> {
                let ms = monitors.as_array().ok_or_else(|| no_size("not a list".into()))?;
                let vals: Option<Vec<i64>> = ms.iter().map(|m| m.get(k).and_then(Value::as_i64)).collect();
                vals.and_then(|v| v.into_iter().min()).ok_or_else(|| no_size(format!("no {k}")))
            };
            min = Some((dim("width")? as f64 * a.threshold, dim("height")? as f64 * a.threshold));
        }
    }
    let check_fit = |wall: &Path| -> Option<Option<CachedWall>> {
        match min {
            None => Some(None),
            Some((min_w, min_h)) => {
                let (w, h, cached) = size(&ctx.p.c_cache, wall, min_w, min_h)?;
                (w as f64 >= min_w && h as f64 >= min_h).then_some(cached)
            }
        }
    };
    let last = match fs::read_to_string(ctx.p.wall_dir().join("path.txt")) {
        Ok(last) => Some(PathBuf::from(last)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(fail(format!("cannot read the current wallpaper: {e}"))),
    };
    // Draw until one fits, so only the wallpapers drawn are measured: a new video's size takes an
    // ffmpeg run. The first that fits is still a uniform pick among all that do.
    let mut current = None;
    while !walls.is_empty() {
        let wall = walls.swap_remove(rand_below(walls.len()));
        if last.as_ref() == Some(&wall) {
            current = Some(wall);
        } else if let Some(cached) = check_fit(&wall) {
            return set_with_cache(ctx, &wall, a.no_smart, cached);
        }
    }
    // Python's own `except ValueError` swallows "Only valid wallpaper is current", then
    // random.choice([]) raises IndexError
    Err(fail(if current.is_some_and(|w| check_fit(&w).is_some()) {
        "Cannot choose from an empty sequence"
    } else {
        "No valid wallpapers found"
    }))
}

/// `get_wallpaper()`
pub fn current(ctx: &Ctx) -> Result<Option<String>, Stop> {
    match fs::read(ctx.p.wall_dir().join("path.txt")) {
        Ok(b) => String::from_utf8(b).map(Some).map_err(|_| fail("the current wallpaper's path is not UTF-8")),
        Err(_) => Ok(None),
    }
}
