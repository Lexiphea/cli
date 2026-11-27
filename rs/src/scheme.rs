//! Colour schemes, ported from the Python CLI's `utils/scheme.py` and `subcommands/scheme.py`.
//!
//! Commands first run as a plan whose only side effect is filling caches. Writes, symlinks,
//! notifications and prints are recorded as [`Effect`]s and run once the plan finished.

use crate::colours;
use crate::util::{
    Colours, Paths, char_slice, dump_map, dump_str, dumps_map, py_int16, py_repr_list, rand_below, read_text,
};
use image::RgbImage;
use serde_json::Value;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

pub const VARIANTS: [&str; 9] =
    ["tonalspot", "vibrant", "expressive", "fidelity", "fruitsalad", "monochrome", "neutral", "rainbow", "content"];

const NO_WALL: &str =
    "No wallpaper set. Please set a wallpaper via `caelestia wallpaper` before setting a dynamic scheme.";

/// Why a plan stopped early.
#[derive(Debug)]
pub enum Stop {
    /// An error (exit 1). Effects recorded so far still run, as they did in the Python CLI.
    Fail(String),
    /// A FileNotFoundError that some callers turn into a ValueError.
    Missing,
    /// A bad command line (exit 2).
    Usage(String),
    /// `-h`/`--help`
    Help,
}

pub fn fail(msg: impl Into<String>) -> Stop {
    Stop::Fail(msg.into())
}

pub enum Effect {
    /// `atomic_write`
    Write(PathBuf, String),
    /// `Path.write_text`
    Text(PathBuf, String),
    /// unlink, then symlink `.0` -> `.1`
    Link(PathBuf, PathBuf),
    Notify(Vec<String>),
    Print(String),
}

#[derive(Clone)]
pub struct Scheme {
    pub name: String,
    pub flavour: String,
    pub mode: String,
    pub variant: String,
    pub colours: Colours,
    pub notify: bool,
}

impl Scheme {
    pub fn to_json(&self) -> String {
        let mut s = String::with_capacity(self.colours.len() * 28 + 128);
        s.push_str("{\"name\": ");
        dump_str(&self.name, &mut s);
        s.push_str(", \"flavour\": ");
        dump_str(&self.flavour, &mut s);
        s.push_str(", \"mode\": ");
        dump_str(&self.mode, &mut s);
        s.push_str(", \"variant\": ");
        dump_str(&self.variant, &mut s);
        s.push_str(", \"colours\": ");
        dump_map(&self.colours, &mut s);
        s.push('}');
        s
    }
}

/// Plan state: Python's global `get_scheme()` object plus the recorded effects.
pub struct Ctx {
    pub p: Paths,
    scheme: Option<Scheme>,
    /// The thumbnail dynamic colours come from (`wallpaper/thumbnail.jpg`, or the one `wallpaper -f` is about to link)
    pub thumb: PathBuf,
    /// Decoded `thumb` pixels and hash when already in memory from a cold cache fill, to avoid re-reading/decoding.
    pub thumb_rgb: Option<RgbImage>,
    pub thumb_hash: Option<String>,
    pub effects: Vec<Effect>,
    /// `theme.lock`, held from [`Ctx::lock`] until the process exits
    lock: Option<File>,
}

/// A JSON object whose values are all strings, as colours must be.
pub fn as_colours(v: Value) -> Option<Colours> {
    match v {
        Value::Object(m) if m.values().all(Value::is_string) => Some(m),
        _ => None,
    }
}

/// scheme.json's contents, if they have every field.
fn scheme_from_json(v: Value) -> Option<Scheme> {
    let Value::Object(m) = v else { return None };
    let field = |k| m.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Scheme {
        name: field("name")?,
        flavour: field("flavour")?,
        mode: field("mode")?,
        variant: field("variant")?,
        colours: m.get("colours").cloned().and_then(as_colours)?,
        notify: false,
    })
}

/// `read_colours_from_file`. Malformed lines are a ValueError in Python.
fn read_colours(path: &Path) -> Result<Colours, Stop> {
    let text = read_text(path).map_err(|e| fail(format!("cannot read {}: {e}", path.display())))?;
    let mut c = Colours::with_capacity(128);
    for_each_py_line(&text, |line| {
        if line.is_empty() {
            return Ok(());
        }
        let Some((k, v)) = line.split_once(' ') else {
            return Err(fail(format!("bad colour line in {}: {line:?}", path.display())));
        };
        if v.contains(' ') {
            return Err(fail(format!("bad colour line in {}: {line:?}", path.display())));
        }
        let v = v.trim();
        c.insert(k.trim().to_owned(), v.strip_prefix('#').unwrap_or(v).to_owned().into());
        Ok(())
    })?;
    Ok(c)
}

/// Append `text`'s colour lines directly as a JSON object into `out`.
/// Returns `false` (leaving `out` unchanged) if any line is malformed.
fn stream_colours_json(text: &str, out: &mut String) -> bool {
    let mark = out.len();
    out.push('{');
    let mut first = true;
    let ok = for_each_py_line(text, |line| {
        if line.is_empty() {
            return Ok(());
        }
        let Some((k, v)) = line.split_once(' ') else {
            return Err(Stop::Missing);
        };
        if v.contains(' ') {
            return Err(Stop::Missing);
        }
        if !first {
            out.push_str(", ");
        }
        first = false;
        dump_str(k.trim(), out);
        out.push_str(": ");
        let v = v.trim();
        dump_str(v.strip_prefix('#').unwrap_or(v), out);
        Ok(())
    })
    .is_ok();
    if ok {
        out.push('}');
        true
    } else {
        out.truncate(mark);
        false
    }
}

/// `str.splitlines()` without allocating a `Vec`.
fn for_each_py_line(s: &str, mut f: impl FnMut(&str) -> Result<(), Stop>) -> Result<(), Stop> {
    if s.is_ascii() {
        let b = s.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if matches!(c, b'\n' | b'\r' | 0x0b | 0x0c | 0x1c | 0x1d | 0x1e) {
                f(&s[start..i])?;
                i += 1;
                if c == b'\r' && b.get(i) == Some(&b'\n') {
                    i += 1;
                }
                start = i;
            } else {
                i += 1;
            }
        }
        if start < b.len() {
            f(&s[start..])?;
        }
        return Ok(());
    }
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            f(&s[start..i])?;
            start = i + c.len_utf8();
            if c == '\r' && it.peek().is_some_and(|&(_, n)| n == '\n') {
                it.next();
                start += 1;
            }
        }
    }
    if start < s.len() {
        f(&s[start..])?;
    }
    Ok(())
}

fn list_dir(dir: &Path, want_dir: bool) -> Result<Vec<String>, Stop> {
    let mut v = Vec::new();
    let err = |e: io::Error| fail(format!("cannot list {}: {e}", dir.display()));
    for e in fs::read_dir(dir).map_err(err)? {
        let e = e.map_err(err)?;
        let ft = e.file_type().map_err(err)?;
        let ok = if ft.is_symlink() {
            let p = e.path();
            if want_dir { p.is_dir() } else { p.is_file() }
        } else if want_dir {
            ft.is_dir()
        } else {
            ft.is_file()
        };
        if ok {
            let fname = e.file_name();
            let s = fname.to_str().ok_or_else(|| fail(format!("{} is not UTF-8", e.path().display())))?;
            let name = if want_dir { s } else { Path::new(s).file_stem().and_then(|x| x.to_str()).unwrap_or(s) };
            v.push(name.to_owned());
        }
    }
    Ok(v)
}

fn pick(v: &[String]) -> Result<String, Stop> {
    if v.is_empty() { Err(fail("Cannot choose from an empty sequence")) } else { Ok(v[rand_below(v.len())].clone()) }
}

impl Ctx {
    pub fn new(p: Paths) -> Self {
        let thumb = p.wall_dir().join("thumbnail.jpg");
        Ctx { p, scheme: None, thumb, thumb_rgb: None, thumb_hash: None, effects: Vec::new(), lock: None }
    }

    /// Wait for any other command changing the scheme or wallpaper to finish, so that the state
    /// this one reads and the themes it writes always match. Call before reading any state.
    pub fn lock(&mut self) -> Result<(), Stop> {
        let path = self.p.c_state.join("theme.lock");
        let open = || OpenOptions::new().write(true).create(true).open(&path);
        let f = match open() {
            Ok(f) => Ok(f),
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir_all(&self.p.c_state).and_then(|()| open()),
            Err(e) => Err(e),
        }
        .and_then(|f| f.lock().map(|()| f));
        self.lock = Some(f.map_err(|e| fail(format!("cannot lock {}: {e}", path.display())))?);
        Ok(())
    }

    pub fn cur(&self) -> &Scheme {
        self.scheme.as_ref().expect("scheme loaded")
    }

    fn cur_mut(&mut self) -> &mut Scheme {
        self.scheme.as_mut().expect("scheme loaded")
    }

    /// `get_scheme()`: scheme.json, or the default scheme (saved) if it's missing or invalid.
    pub fn load_scheme(&mut self) -> Result<(), Stop> {
        if self.scheme.is_some() {
            return Ok(());
        }
        let parsed = fs::read_to_string(self.p.scheme_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .and_then(scheme_from_json);
        let scheme = match parsed {
            Some(s) => s,
            None => {
                let s = Scheme {
                    colours: read_colours(&self.colours_path("catppuccin", "mocha", "dark"))?,
                    name: "catppuccin".into(),
                    flavour: "mocha".into(),
                    mode: "dark".into(),
                    variant: "tonalspot".into(),
                    notify: false,
                };
                self.effects.push(Effect::Write(self.p.scheme_path(), s.to_json()));
                s
            }
        };
        self.scheme = Some(scheme);
        Ok(())
    }

    fn schemes_dir(&self) -> PathBuf {
        self.p.cli_data.join("schemes")
    }

    pub fn names(&self) -> Result<Vec<String>, Stop> {
        let mut v = list_dir(&self.schemes_dir(), true)?;
        v.push("dynamic".into());
        Ok(v)
    }

    pub fn flavours(&self, name: &str) -> Result<Vec<String>, Stop> {
        if name == "dynamic" {
            return Ok(vec!["default".into(), "hard".into()]);
        }
        list_dir(&self.schemes_dir().join(name), true)
    }

    pub fn modes(&self, name: &str, flavour: &str) -> Result<Vec<String>, Stop> {
        if name == "dynamic" {
            return Ok(vec!["light".into(), "dark".into()]);
        }
        list_dir(&self.schemes_dir().join(name).join(flavour), false)
    }

    fn colours_path(&self, name: &str, flavour: &str, mode: &str) -> PathBuf {
        self.schemes_dir().join(name).join(flavour).join(mode).with_extension("txt")
    }

    /// `material.get_colours_for_image`: the dynamic scheme for a thumbnail, cached.
    pub fn image_colours(&self, image: &Path, variant: &str, flavour: &str, mode: &str) -> Result<Colours, Stop> {
        let same = image == self.thumb;
        let decoded = same.then_some(self.thumb_rgb.as_ref()).flatten();
        let hash = same.then_some(self.thumb_hash.as_deref()).flatten();
        colours::for_image(&self.p.c_cache, image, variant, flavour, mode, decoded, hash).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Stop::Missing,
            _ => fail(format!("cannot generate colours for {}: {e}", image.display())),
        })
    }

    fn notify(&mut self, title: &str, body: String) {
        if self.cur().notify {
            self.effects.push(Effect::Notify(vec!["-u".into(), "critical".into(), title.into(), body]));
        }
    }

    fn save(&mut self) {
        self.effects.push(Effect::Write(self.p.scheme_path(), self.cur().to_json()));
    }

    /// `Scheme._update_colours`
    fn refresh(&mut self) -> Result<(), Stop> {
        let s = self.cur();
        let colours = if s.name == "dynamic" {
            match self.image_colours(&self.thumb, &s.variant, &s.flavour, &s.mode) {
                Err(Stop::Missing) => {
                    self.notify("Unable to set dynamic scheme", NO_WALL.into());
                    return Err(fail(NO_WALL));
                }
                r => r?,
            }
        } else {
            read_colours(&self.colours_path(&s.name, &s.flavour, &s.mode))?
        };
        self.cur_mut().colours = colours;
        Ok(())
    }

    /// `Scheme.update_colours`
    pub fn update(&mut self) -> Result<(), Stop> {
        self.refresh()?;
        self.save();
        Ok(())
    }

    fn check_mode(&mut self) -> Result<(), Stop> {
        let s = self.cur();
        let modes = self.modes(&s.name, &s.flavour)?;
        if !modes.contains(&s.mode) {
            self.cur_mut().mode = modes.first().ok_or_else(|| fail(format!("scheme {} has no modes", s.name)))?.clone();
        }
        Ok(())
    }

    /// The `name` setter. argparse `choices` already rejected unknown names, so its notify branch can't run.
    fn set_name(&mut self, name: &str) -> Result<bool, Stop> {
        if name == self.cur().name {
            return Ok(false);
        }
        self.cur_mut().name = name.into();
        let flavours = self.flavours(name)?;
        if !flavours.contains(&self.cur().flavour) {
            self.cur_mut().flavour =
                flavours.first().ok_or_else(|| fail(format!("scheme {name} has no flavours")))?.clone();
        }
        self.check_mode()?;
        Ok(true)
    }

    fn set_flavour(&mut self, flavour: &str) -> Result<bool, Stop> {
        if flavour == self.cur().flavour {
            return Ok(false);
        }
        let flavours = self.flavours(&self.cur().name)?;
        if !flavours.iter().any(|f| f == flavour) {
            let list = py_repr_list(&flavours);
            let body = format!(
                "\"{flavour}\" is not a valid flavour of scheme \"{}\".\nValid flavours are: {list}",
                self.cur().name
            );
            self.notify("Unable to set scheme flavour", body);
            return Err(fail(format!("Invalid scheme flavour: \"{flavour}\". Valid flavours: {list}")));
        }
        self.cur_mut().flavour = flavour.into();
        self.check_mode()?;
        Ok(true)
    }

    pub fn set_mode(&mut self, mode: &str) -> Result<bool, Stop> {
        if mode == self.cur().mode {
            return Ok(false);
        }
        let s = self.cur();
        let modes = self.modes(&s.name, &s.flavour)?;
        if !modes.iter().any(|m| m == mode) {
            let body = format!("Scheme \"{} {}\" does not have a {mode} mode.", s.name, s.flavour);
            self.notify("Unable to set scheme mode", body);
            return Err(fail(format!("Invalid scheme mode: \"{mode}\". Valid modes: {}", py_repr_list(&modes))));
        }
        self.cur_mut().mode = mode.into();
        Ok(true)
    }

    pub fn set_variant(&mut self, variant: &str) -> Result<bool, Stop> {
        if variant == self.cur().variant {
            return Ok(false);
        }
        self.cur_mut().variant = variant.into();
        Ok(true)
    }

    fn set_random(&mut self) -> Result<(), Stop> {
        let name = pick(&self.names()?)?;
        let flavour = pick(&self.flavours(&name)?)?;
        let mode = pick(&self.modes(&name, &flavour)?)?;
        let s = self.cur_mut();
        (s.name, s.flavour, s.mode) = (name, flavour, mode);
        self.update()
    }

    pub fn print(&mut self, s: String) {
        self.effects.push(Effect::Print(s));
    }
}

pub struct SetArgs {
    pub notify: bool,
    pub random: bool,
    pub name: Option<String>,
    pub flavour: Option<String>,
    pub mode: Option<String>,
    pub variant: Option<String>,
}

/// `scheme set`. Returns whether to apply the scheme's colours.
pub fn set(ctx: &mut Ctx, a: &SetArgs) -> Result<bool, Stop> {
    ctx.load_scheme()?;
    if a.notify {
        ctx.cur_mut().notify = true;
    }
    // argparse values are only acted on when truthy, so empty strings count as absent
    let nonempty = |o: &Option<String>| o.clone().filter(|s| !s.is_empty());
    let (name, flavour, mode, variant) =
        (nonempty(&a.name), nonempty(&a.flavour), nonempty(&a.mode), nonempty(&a.variant));
    if a.random {
        ctx.set_random()?;
    } else if name.is_some() || flavour.is_some() || mode.is_some() || variant.is_some() {
        let mut changed = false;
        if let Some(n) = name {
            changed |= ctx.set_name(&n)?;
        }
        if let Some(f) = flavour {
            changed |= ctx.set_flavour(&f)?;
        }
        if let Some(m) = mode {
            changed |= ctx.set_mode(&m)?;
        }
        if let Some(v) = variant {
            changed |= ctx.set_variant(&v)?;
        }
        if changed {
            ctx.update()?;
        }
    } else {
        ctx.print("No args given. Use --name, --flavour, --mode, --variant or --random to set a scheme".into());
        return Ok(false);
    }
    Ok(true)
}

/// `scheme get`. Flags are name, flavour, mode, variant.
pub fn get(ctx: &mut Ctx, flags: [bool; 4]) -> Result<(), Stop> {
    ctx.load_scheme()?;
    if flags.iter().any(|&f| f) {
        let s = ctx.cur();
        let out: Vec<String> = flags
            .into_iter()
            .zip([&s.name, &s.flavour, &s.mode, &s.variant])
            .filter_map(|(on, v)| on.then(|| v.clone()))
            .collect();
        for v in out {
            ctx.print(v);
        }
        return Ok(());
    }
    // Scheme.__str__
    let s = ctx.cur();
    let mut out = String::with_capacity(s.colours.len() * 48 + 128);
    let _ = write!(
        out,
        "Current scheme:\n    Name: {}\n    Flavour: {}\n    Mode: {}\n    Variant: {}\n    Colours:",
        s.name, s.flavour, s.mode, s.variant
    );
    for (n, c) in &s.colours {
        let c = c.as_str().unwrap_or_default();
        let ch = |a| py_int16(&char_slice(c, a, a + 2)).ok_or_else(|| fail(format!("invalid colour {n}: {c:?}")));
        let _ = write!(out, "\n        {n}: \x1b[38;2;{};{};{}m{c}\x1b[0m", ch(0)?, ch(2)?, ch(4)?);
    }
    ctx.print(out);
    Ok(())
}

/// `scheme list`. Flags are names, flavours, modes, variants.
pub fn list(ctx: &mut Ctx, flags: [bool; 4]) -> Result<(), Stop> {
    let multiple = flags.iter().filter(|&&f| f).count() > 1;
    if flags.iter().any(|&f| f) {
        for (i, label) in ["Names:", "Flavours:", "Modes:", "Variants:"].into_iter().enumerate() {
            if !flags[i] {
                continue;
            }
            let items = match i {
                0 => ctx.names()?,
                1 => {
                    ctx.load_scheme()?;
                    ctx.flavours(&ctx.cur().name)?
                }
                2 => {
                    ctx.load_scheme()?;
                    ctx.modes(&ctx.cur().name, &ctx.cur().flavour)?
                }
                _ => VARIANTS.iter().map(|v| v.to_string()).collect(),
            };
            let line = if multiple {
                std::iter::once(label.to_owned()).chain(items).collect::<Vec<_>>().join(" ")
            } else {
                items.join("\n")
            };
            ctx.print(line);
        }
        return Ok(());
    }

    ctx.load_scheme()?;
    let (cur_variant, cur_flavour, cur_mode) = {
        let cur = ctx.cur();
        (cur.variant.clone(), cur.flavour.clone(), cur.mode.clone())
    };
    let cur_mode_file = format!("{cur_mode}.txt");
    let mut out = String::with_capacity(80 * 1024);
    out.push('{');
    let mut first_scheme = true;
    let mut path_buf = ctx.schemes_dir();
    for name in ctx.names()? {
        if !first_scheme {
            out.push_str(", ");
        }
        first_scheme = false;
        dump_str(&name, &mut out);
        out.push_str(": {");
        if name == "dynamic" {
            // get_colours_for_image() reads the *global* scheme, so every dynamic flavour is the same
            if let Ok(c) = ctx.image_colours(&ctx.thumb, &cur_variant, &cur_flavour, &cur_mode) {
                let dyn_json = dumps_map(&c);
                out.push_str("\"default\": ");
                out.push_str(&dyn_json);
                out.push_str(", \"hard\": ");
                out.push_str(&dyn_json);
            }
        } else {
            let mut first_flavour = true;
            for flavour in ctx.flavours(&name)? {
                // Fast path: open `<cur_mode>.txt` directly without listing the flavour directory.
                path_buf.push(&name);
                path_buf.push(&flavour);
                path_buf.push(&cur_mode_file);
                let text = match read_text(&path_buf) {
                    Ok(t) => Some(t),
                    Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::IsADirectory) => {
                        let modes = ctx.modes(&name, &flavour)?;
                        modes.first().and_then(|m| read_text(&ctx.colours_path(&name, &flavour, m)).ok())
                    }
                    Err(_) => None,
                };
                path_buf.pop();
                path_buf.pop();
                path_buf.pop();
                if let Some(text) = text {
                    let mark = out.len();
                    if !first_flavour {
                        out.push_str(", ");
                    }
                    dump_str(&flavour, &mut out);
                    out.push_str(": ");
                    if stream_colours_json(&text, &mut out) {
                        first_flavour = false;
                    } else {
                        out.truncate(mark);
                    }
                }
            }
        }
        out.push('}');
    }
    out.push('}');
    ctx.print(out);
    Ok(())
}
