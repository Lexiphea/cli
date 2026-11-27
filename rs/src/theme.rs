//! App themes: `utils/theme.py` and `utils/colour.py`.

use crate::scheme::{Scheme, Stop, fail};
use crate::util::{
    Colours, Paths, atomic_write, char_slice, dumps, dumps_map, file_name, is_lua_config, new_session, out, py_int16,
    read_text, truthy, warn, which,
};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;

const DISCORD_CLIENTS: [&str; 6] = ["Equicord", "Vencord", "BetterDiscord", "equibop", "vesktop", "legcord"];
const SEQUENCE_KEYS: [&str; 21] = [
    "onSurface",
    "surface",
    "secondary",
    "term0",
    "term1",
    "term2",
    "term3",
    "term4",
    "term5",
    "term6",
    "term7",
    "term8",
    "term9",
    "term10",
    "term11",
    "term12",
    "term13",
    "term14",
    "term15",
    "primary",
    "tertiary",
];

/// `cli.json`, checked up front so a bad value fails before anything is written.
#[derive(Default)]
pub struct Config {
    /// Invalid JSON: Python warns (on stdout) each time it reads the config, and uses `{}`.
    invalid: bool,
    root: Map<String, Value>,
}

impl Config {
    pub fn load(p: &Paths) -> Result<Config, Stop> {
        let path = p.c_config.join("cli.json");
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(fail(format!("cannot read {}: {e}", path.display()))),
        };
        match String::from_utf8(bytes).ok().and_then(|t| serde_json::from_str(&t).ok()) {
            Some(Value::Object(root)) => Ok(Config { invalid: false, root }),
            Some(_) => Err(fail("cli.json must be a JSON object")),
            None => Ok(Config { invalid: true, root: Map::new() }),
        }
    }

    /// `get_config().get(key, {})`, which must be a dict.
    pub fn section(&self, key: &str) -> Result<&Map<String, Value>, Stop> {
        static EMPTY: OnceLock<Map<String, Value>> = OnceLock::new();
        match self.root.get(key) {
            None => Ok(EMPTY.get_or_init(Map::new)),
            Some(Value::Object(m)) => Ok(m),
            Some(_) => Err(fail(format!("cli.json: \"{key}\" must be an object"))),
        }
    }

    /// The warning `get_config()` prints on every read of an invalid config.
    pub fn warn_invalid(&self) {
        if self.invalid {
            warn("failed to parse config, invalid JSON");
        }
    }
}

/// A truthy `postHook` must be a string.
pub fn post_hook(section: &Map<String, Value>) -> Result<Option<String>, Stop> {
    match section.get("postHook") {
        Some(v) if truthy(v) => {
            v.as_str().map(|s| Some(s.to_owned())).ok_or_else(|| fail("cli.json: postHook must be a string"))
        }
        _ => Ok(None),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect())
}

/// `cfg.get(f"iconTheme{Mode}") or cfg.get("iconTheme")`
fn icon_theme(cfg: &Map<String, Value>, mode: &str) -> Result<Option<String>, Stop> {
    let v = match cfg.get(&format!("iconTheme{}", capitalize(mode))) {
        Some(v) if truthy(v) => Some(v),
        _ => cfg.get("iconTheme"),
    };
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(fail("cli.json: theme.iconTheme must be a string")),
    }
}

fn discord_clients(cfg: &Map<String, Value>) -> Result<Vec<String>, Stop> {
    match cfg.get("discordClients") {
        None => Ok(DISCORD_CLIENTS.iter().map(|s| s.to_string()).collect()),
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => {
            Ok(a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        }
        Some(_) => Err(fail("cli.json: theme.discordClients must be a list of strings")),
    }
}

fn check(cfg: &Map<String, Value>, key: &str) -> bool {
    cfg.get(key).is_none_or(truthy)
}

/// Everything about the config and colours that would otherwise fail half-way through `apply_colours`.
pub fn precheck(cfg: &Config, s: &Scheme) -> Result<(), Stop> {
    let theme = cfg.section("theme")?;
    if check(theme, "enableTerm")
        && let Some(k) = SEQUENCE_KEYS.iter().find(|k| !s.colours.contains_key(**k))
    {
        return Err(fail(format!("the scheme has no {k} colour")));
    }
    discord_clients(theme)?;
    icon_theme(theme, &s.mode)?;
    post_hook(theme)?;
    Ok(())
}

fn col<'a>(c: &'a Colours, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn colours_iter(c: &Colours) -> impl Iterator<Item = (&str, &str)> {
    c.iter().map(|(k, v)| (k.as_str(), v.as_str().unwrap_or_default()))
}

fn gen_conf(c: &Colours) -> String {
    let mut s = String::with_capacity(c.len() * 24);
    for (n, v) in colours_iter(c) {
        s.push('$');
        s.push_str(n);
        s.push_str(" = ");
        s.push_str(v);
        s.push('\n');
    }
    s
}

fn gen_lua(c: &Colours) -> String {
    let mut s = String::with_capacity(c.len() * 28 + 16);
    s.push_str("return {\n");
    for (n, v) in colours_iter(c) {
        s.push_str("  ");
        s.push_str(n);
        s.push_str(" = \"");
        s.push_str(v);
        s.push_str("\",\n");
    }
    s.push('}');
    s
}

/// The Discord theme. Its fields are `{{ $name }}`, `{{ $name lightness P }}` (Sass's `color.scale`:
/// HSL lightness P% of the way to white, or to black when negative) and `{{ $name alpha A }}`.
fn gen_discord(c: &Colours, template: &Path) -> io::Result<String> {
    Ok(replace_fields_into(&read_text(template)?, None, |field, out| {
        let mut words = field.split_whitespace();
        let Some(first) = words.next().and_then(|w| w.strip_prefix('$')) else { return false };
        let Some(hex) = c.get(first).and_then(Value::as_str) else { return false };
        let Some(n) = hex.get(..6).and_then(|h| u32::from_str_radix(h, 16).ok()) else { return false };
        let rgb = [16, 8, 0].map(|s| n >> s & 0xff);
        match (words.next(), words.next(), words.next()) {
            (None, _, _) => {
                out.push('#');
                out.push_str(hex);
                true
            }
            (Some("lightness"), Some(p), None) => {
                let Ok(p) = p.parse::<f64>() else { return false };
                let p = p / 100.0;
                let rgb = rgb.map(|v| f64::from(v) / 255.0);
                let l = (rgb.iter().copied().fold(0.0, f64::max) + rgb.iter().copied().fold(1.0, f64::min)) / 2.0;
                let l2 = if p > 0.0 { l + (1.0 - l) * p } else { l + l * p };
                // Each channel's distance from l, over the most chroma l allows, depends only on hue and
                // saturation, so it carries over to the new lightness
                let room = |l: f64| 1.0 - (2.0 * l - 1.0).abs();
                let [r, g, b] = rgb.map(|v| {
                    let v = if room(l) == 0.0 { l2 } else { l2 + (v - l) / room(l) * room(l2) };
                    (v * 255.0).round() as u8
                });
                let _ = write!(out, "#{r:02x}{g:02x}{b:02x}");
                true
            }
            (Some("alpha"), Some(a), None) => {
                let _ = write!(out, "rgba({}, {}, {}, {a})", rgb[0], rgb[1], rgb[2]);
                true
            }
            _ => false,
        }
    }))
}

fn gen_replace(c: &Colours, template: &Path, hash: bool) -> io::Result<String> {
    gen_replace_extra(c, template, hash, None)
}

fn gen_replace_extra(c: &Colours, template: &Path, hash: bool, extra: Option<(&str, &str)>) -> io::Result<String> {
    Ok(replace_fields_into(&read_text(template)?, None, |group, out| {
        let Some(name) = group.strip_prefix(" $").and_then(|s| s.strip_suffix(' ')) else { return false };
        if let Some(v) = c.get(name).and_then(Value::as_str) {
            if hash {
                out.push('#');
            }
            out.push_str(v);
            return true;
        }
        if let Some((k, to)) = extra
            && k == name
        {
            out.push_str(to);
            return true;
        }
        false
    }))
}

enum HexParts {
    Ascii([u8; 8]),
    Other([String; 4]),
}

/// `colour.Colour`
struct Colour {
    hex: HexParts,
    rgb: [i64; 4],
    hsl: [i64; 3],
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(a: u8, b: u8) -> Option<i64> {
    Some(i64::from((hex_nibble(a)? << 4) | hex_nibble(b)?))
}

impl Colour {
    fn new(hex: &str) -> Result<Colour, String> {
        let (hex_parts, rgb) = if (hex.len() == 6 || hex.len() == 8) && hex.is_ascii() {
            let b = hex.as_bytes();
            let mut h = [b'f'; 8];
            h[..b.len()].copy_from_slice(b);
            if let (Some(r), Some(g), Some(bl), Some(a)) =
                (hex_byte(h[0], h[1]), hex_byte(h[2], h[3]), hex_byte(h[4], h[5]), hex_byte(h[6], h[7]))
            {
                (HexParts::Ascii(h), [r, g, bl, a])
            } else {
                Self::parse_slow(hex)?
            }
        } else {
            Self::parse_slow(hex)?
        };
        let [r, g, b] = [rgb[0], rgb[1], rgb[2]].map(|v| v as f64 / 255.0);
        let (cmax, cmin) = (r.max(g).max(b), r.min(g).min(b));
        let delta = cmax - cmin;
        let l = (cmax + cmin) / 2.0;
        let s = if delta == 0.0 { 0.0 } else { delta / (1.0 - (2.0 * l - 1.0).abs()) };
        let h = if delta == 0.0 {
            0.0
        } else if cmax == r {
            60.0 * ((g - b) / delta).rem_euclid(6.0)
        } else if cmax == g {
            60.0 * ((b - r) / delta + 2.0)
        } else {
            60.0 * ((r - g) / delta + 4.0)
        };
        // Python's round() rounds half to even
        let hsl = [h, s * 100.0, l * 100.0].map(|x| x.round_ties_even() as i64);
        Ok(Colour { hex: hex_parts, rgb, hsl })
    }

    fn parse_slow(hex: &str) -> Result<(HexParts, [i64; 4]), String> {
        let mut hex = hex.to_owned();
        while hex.chars().count() < 8 {
            hex.push('f');
        }
        let parts = [0, 2, 4, 6].map(|i| char_slice(&hex, i, i + 2));
        let mut rgb = [0; 4];
        for (v, h) in rgb.iter_mut().zip(&parts) {
            *v = py_int16(h).ok_or_else(|| format!("invalid literal for int() with base 16: '{h}'"))?;
        }
        Ok((HexParts::Other(parts), rgb))
    }

    fn write_form(&self, form: &str, out: &mut String) -> bool {
        let [r, g, b, a] = self.rgb;
        let [h, s, l] = self.hsl;
        match form {
            "hex" => match &self.hex {
                HexParts::Ascii(h) => out.push_str(std::str::from_utf8(&h[..6]).expect("ascii")),
                HexParts::Other(p) => {
                    out.push_str(&p[0]);
                    out.push_str(&p[1]);
                    out.push_str(&p[2]);
                }
            },
            "hexalpha" => match &self.hex {
                HexParts::Ascii(h) => out.push_str(std::str::from_utf8(h).expect("ascii")),
                HexParts::Other(p) => {
                    for s in p {
                        out.push_str(s);
                    }
                }
            },
            "rgb" => {
                let _ = write!(out, "rgb({r},{g},{b})");
            }
            "rgbalpha" => {
                let _ = write!(out, "rgba({r},{g},{b},{a})");
            }
            "red" => {
                let _ = write!(out, "{r}");
            }
            "green" => {
                let _ = write!(out, "{g}");
            }
            "blue" => {
                let _ = write!(out, "{b}");
            }
            "hsl" => {
                let _ = write!(out, "hsl({h},{s}%,{l}%)");
            }
            "hue" => {
                let _ = write!(out, "{h}");
            }
            "saturation" => {
                let _ = write!(out, "{s}");
            }
            "lightness" => {
                let _ = write!(out, "{l}");
            }
            _ => return false,
        }
        true
    }
}

/// Lazy cache of parsed [`Colour`]s for dynamic templates, avoiding parsing unused colours.
struct DynColours<'a> {
    c: &'a Colours,
    cache: HashMap<&'a str, Colour>,
}

impl<'a> DynColours<'a> {
    fn new(c: &'a Colours) -> Self {
        Self { c, cache: HashMap::new() }
    }

    fn get(&mut self, name: &str) -> Result<Option<&Colour>, String> {
        if self.cache.contains_key(name) {
            return Ok(self.cache.get(name));
        }
        let Some((k, v)) = self.c.get_key_value(name) else {
            return Ok(None);
        };
        let col = Colour::new(v.as_str().unwrap_or_default())?;
        Ok(Some(self.cache.entry(k.as_str()).or_insert(col)))
    }
}

/// `re.sub(r"\{\{((?:(?!\{\{|\}\}).)*)\}\}", f, t)`: the field runs to the first `{{`, `}}` or newline.
/// When `mode` is `Some`, also replaces `r"\{\{\s*mode\s*\}\}"` (including across newlines) in the same pass.
fn replace_fields_into(t: &str, mode: Option<&str>, mut f: impl FnMut(&str, &mut String) -> bool) -> String {
    let mut res = String::with_capacity(t.len());
    let mut i = 0;
    while let Some(off) = t[i..].find("{{") {
        let start = i + off;
        res.push_str(&t[i..start]);
        let rest = &t[start + 2..];
        let b = rest.as_bytes();
        let pair = |j: usize, c: u8| b[j] == c && b.get(j + 1) == Some(&c);
        let mut end = 0;
        while end < b.len() && b[end] != b'\n' && !pair(end, b'{') && !pair(end, b'}') {
            end += 1;
        }
        if rest[end..].starts_with("}}") {
            let group = &rest[..end];
            if !f(group, &mut res) {
                if let Some(m) = mode
                    && group.trim() == "mode"
                {
                    res.push_str(m);
                } else {
                    res.push_str(&t[start..start + 2 + end + 2]);
                }
            }
            i = start + 2 + end + 2;
        } else if let Some(m) = mode
            && b.get(end) == Some(&b'\n')
            && let Some(after) =
                rest.trim_start().strip_prefix("mode").map(str::trim_start).and_then(|s| s.strip_prefix("}}"))
        {
            res.push_str(m);
            i = t.len() - after.len();
        } else {
            res.push('{');
            i = start + 1;
        }
    }
    res.push_str(&t[i..]);
    res
}

fn gen_replace_dynamic(dyn_c: &mut DynColours, template: &Path, mode: &str) -> Result<String, String> {
    let t = read_text(template).map_err(|e| e.to_string())?;
    let mut err = None;
    let filled = replace_fields_into(&t, Some(mode), |group, out| {
        if err.is_some() {
            return false;
        }
        let Some((name, form)) = group.trim().split_once('.') else { return false };
        if form.contains('.') {
            return false;
        }
        match dyn_c.get(name) {
            Ok(Some(col)) => col.write_form(form, out),
            Ok(None) => false,
            Err(e) => {
                err = Some(e);
                false
            }
        }
    });
    if let Some(e) = err {
        return Err(e);
    }
    Ok(filled)
}

fn push_ansi(out: &mut String, c: &str, code: &str) {
    out.push_str("\x1b]");
    out.push_str(code);
    out.push_str(";rgb:");
    if c.len() >= 6 && c.is_ascii() {
        out.push_str(&c[0..2]);
        out.push('/');
        out.push_str(&c[2..4]);
        out.push('/');
        out.push_str(&c[4..6]);
    } else {
        let _ = write!(out, "{}/{}/{}", char_slice(c, 0, 2), char_slice(c, 2, 4), char_slice(c, 4, 6));
    }
    out.push_str("\x1b\\");
}

fn gen_sequences(c: &Colours) -> String {
    const TERM_KEYS: [(&str, &str); 16] = [
        ("term0", "4;0"),
        ("term1", "4;1"),
        ("term2", "4;2"),
        ("term3", "4;3"),
        ("term4", "4;4"),
        ("term5", "4;5"),
        ("term6", "4;6"),
        ("term7", "4;7"),
        ("term8", "4;8"),
        ("term9", "4;9"),
        ("term10", "4;10"),
        ("term11", "4;11"),
        ("term12", "4;12"),
        ("term13", "4;13"),
        ("term14", "4;14"),
        ("term15", "4;15"),
    ];
    let mut s = String::with_capacity(512);
    push_ansi(&mut s, col(c, "onSurface"), "10");
    push_ansi(&mut s, col(c, "surface"), "11");
    push_ansi(&mut s, col(c, "secondary"), "12");
    push_ansi(&mut s, col(c, "secondary"), "17");
    for (k, code) in TERM_KEYS {
        push_ansi(&mut s, col(c, k), code);
    }
    push_ansi(&mut s, col(c, "primary"), "4;16");
    push_ansi(&mut s, col(c, "secondary"), "4;17");
    push_ansi(&mut s, col(c, "tertiary"), "4;18");
    s
}

type Res = Result<(), String>;

fn e2s(e: io::Error) -> String {
    e.to_string()
}

fn write(path: PathBuf, content: &str) -> Res {
    atomic_write(&path, content).map_err(e2s)
}

/// `subprocess.run(cmd, stderr=DEVNULL)`, result ignored
fn run_quiet(cmd: &[&str]) -> Res {
    Command::new(cmd[0]).args(&cmd[1..]).stderr(Stdio::null()).status().map_err(e2s)?;
    Ok(())
}

fn apply_terms(p: &Paths, seq: &str) -> Res {
    let state = p.c_state.join("sequences.txt");
    fs::create_dir_all(&p.c_state).map_err(e2s)?;
    fs::write(state, seq).map_err(e2s)?;
    const O_NONBLOCK: i32 = 0o4000;
    const O_NOCTTY: i32 = 0o400;
    for e in fs::read_dir("/dev/pts").map_err(e2s)?.flatten() {
        let pt = e.path();
        if file_name(&pt).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            // Busy, closed or inaccessible terminals are skipped
            if let Ok(mut f) = OpenOptions::new().write(true).custom_flags(O_NONBLOCK | O_NOCTTY).open(&pt) {
                let _ = f.write(seq.as_bytes());
            }
        }
    }
    Ok(())
}

fn apply_hypr(p: &Paths, c: &Colours) -> Res {
    let (ext, conf) = if is_lua_config() { ("lua", gen_lua(c)) } else { ("conf", gen_conf(c)) };
    write(p.config.join(format!("hypr/scheme/current.{ext}")), &conf)
}

fn apply_discord(p: &Paths, c: &Colours, clients: &[String]) -> Res {
    let conf = gen_discord(c, &p.templates().join("discord.css")).map_err(e2s)?;
    for client in clients {
        write(p.config.join(client).join("themes/caelestia.theme.css"), &conf)?;
    }
    Ok(())
}

fn apply_simple(c: &Colours, template: PathBuf, hash: bool, dest: PathBuf, extra: Option<(&str, &str)>) -> Res {
    let t = gen_replace_extra(c, &template, hash, extra).map_err(e2s)?;
    write(dest, &t)
}

fn apply_gtk(p: &Paths, c: &Colours, mode: &str, icon: Option<&str>) -> Res {
    let gtk = gen_replace(c, &p.templates().join("gtk.css"), true).map_err(e2s)?;
    let thunar = gen_replace(c, &p.templates().join("thunar.css"), true).map_err(e2s)?;
    for v in ["gtk-3.0", "gtk-4.0"] {
        write(p.config.join(v).join("gtk.css"), &gtk)?;
        write(p.config.join(v).join("thunar.css"), &thunar)?;
    }
    let icon = icon.map_or_else(|| format!("Papirus-{}", capitalize(mode)), str::to_owned);
    let input = format!("[/]\ngtk-theme='adw-gtk3-dark'\ncolor-scheme='prefer-{mode}'\nicon-theme='{icon}'\n");
    // Most runs only change colours, so skip dconf when the settings are the ones it last loaded
    let last = p.c_state.join("dconf.txt");
    if fs::read_to_string(&last).ok().as_deref() != Some(&input) {
        let mut child = Command::new("dconf")
            .args(["load", "/org/gnome/desktop/interface/"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(e2s)?;
        let _ = child.stdin.take().expect("piped").write_all(input.as_bytes());
        if child.wait().map_err(e2s)?.success() {
            write(last, &input)?;
        }
    }
    sync_papirus(p, col(c, "primary"))
}

fn has_papirus_dir(p: &Paths) -> bool {
    Path::new("/usr/share/icons/Papirus").exists()
        || Path::new("/usr/share/icons/Papirus-Dark").exists()
        || p.home.join(".local/share/icons/Papirus").exists()
        || p.home.join(".icons/Papirus").exists()
}

fn papirus_colour(r: i64, g: i64, b: i64) -> &'static str {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let saturation = if max == 0 { 0 } else { (max - min) * 100 / max };
    if saturation < 20 {
        if max < 85 {
            "black"
        } else if max < 170 {
            "grey"
        } else {
            "white"
        }
    } else {
        hue_colour(r, g, b, max, saturation < 60 && max > 180)
    }
}

fn sync_papirus(p: &Paths, hex: &str) -> Res {
    let ch = |a| py_int16(&char_slice(hex, a, a + 2));
    if let (Some(r), Some(g), Some(b)) = (ch(0), ch(2), ch(4)) {
        let color = papirus_colour(r, g, b);
        let last = p.c_state.join("papirus.txt");
        if fs::read_to_string(&last).ok().as_deref() == Some(color) {
            return Ok(());
        }
        if !which("papirus-folders") || !has_papirus_dir(p) {
            return Ok(());
        }
        let mut cmd = Command::new("sudo");
        cmd.args(["-n", "papirus-folders", "-C", color, "-u"]).stdout(Stdio::null()).stderr(Stdio::null());
        // start_new_session=True, and not waited on
        if new_session(&mut cmd).spawn().is_ok() {
            write(last, color)?;
        }
        return Ok(());
    }
    if !which("papirus-folders") || !has_papirus_dir(p) {
        return Ok(());
    }
    Err(format!("invalid hex colour '{hex}'"))
}

/// `_determine_hue_color`. Python `//` on these non-negative ints is plain integer division.
fn hue_colour(r: i64, g: i64, b: i64, brightness: i64, pale: bool) -> &'static str {
    if b > r && b > g {
        let r_ratio = if b > 0 { r * 100 / b } else { 0 };
        let g_ratio = if b > 0 { g * 100 / b } else { 0 };
        if r_ratio > 70 && g_ratio > 70 {
            if (r - g).abs() < 15 {
                "blue"
            } else if r > g {
                "violet"
            } else {
                "cyan"
            }
        } else if r_ratio > 60 && r > g {
            "violet"
        } else if g_ratio > 60 && g > r {
            "cyan"
        } else {
            "blue"
        }
    } else if r > g && r > b {
        if g > b + 30 {
            let rg_ratio = if r > 0 { g * 100 / r } else { 0 };
            match (pale, rg_ratio > 70) {
                (true, true) if brightness < 220 => "palebrown",
                (true, _) => "paleorange",
                (false, true) if brightness < 180 => "brown",
                (false, _) => "orange",
            }
        } else if b > g + 20 || pale {
            "pink"
        } else {
            "red"
        }
    } else if g > r && g > b {
        if r > b + 30 { "yellow" } else { "green" }
    } else {
        "grey"
    }
}

fn apply_qt(p: &Paths, c: &Colours, mode: &str, icon: Option<&str>) -> Res {
    let colours = gen_replace(c, &p.templates().join(format!("qt{mode}.colors")), true).map_err(e2s)?;
    write(p.config.join("qtengine/caelestia.colors"), &colours)?;
    let m = capitalize(mode);
    let mut config = read_text(&p.templates().join("qtengine.json")).map_err(e2s)?.replace("{{ $mode }}", &m);
    if let Some(icon) = icon {
        config = config.replace(&format!("\"iconTheme\": \"Papirus-{m}\""), &format!("\"iconTheme\": \"{icon}\""));
    }
    write(p.config.join("qtengine/config.json"), &config)
}

fn apply_chromium(c: &Colours) -> Res {
    let surface = c.get("surface").and_then(Value::as_str).ok_or("'surface'")?;
    let mut policy = Map::new();
    policy.insert("BrowserThemeColor".into(), format!("#{surface}").into());
    policy.insert("BrowserColorScheme".into(), "device".into());
    let policy = dumps(&Value::Object(policy));
    for (cmd, dir) in [
        ("chromium", "/etc/chromium/policies/managed"),
        ("brave", "/etc/brave/policies/managed"),
        ("google-chrome-stable", "/etc/opt/chrome/policies/managed"),
    ] {
        if !which(cmd) {
            continue;
        }
        let dir = Path::new(dir);
        if !dir.is_dir() {
            run_quiet(&["sudo", "-n", "mkdir", "-p", &dir.to_string_lossy()])?;
        }
        if !dir.is_dir() {
            out(&format!("Unable to create {} directory", dir.display()));
            continue;
        }
        let mut child = Command::new("sudo")
            .args(["-n", "tee"])
            .arg(dir.join("caelestia.json"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(e2s)?;
        let _ = child.stdin.take().expect("piped").write_all(policy.as_bytes());
        child.wait().map_err(e2s)?;
        Command::new(cmd)
            .args(["--refresh-platform-policy", "--no-startup-window"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(e2s)?;
    }
    Ok(())
}

fn apply_zed(p: &Paths, c: &Colours, mode: &str) -> Res {
    let path = p.config.join("zed/themes/caelestia.json");
    // Zed's file watcher doesn't follow symlinks, so replace one with a regular file
    if path.is_symlink() {
        fs::remove_file(&path).map_err(e2s)?;
    }
    let mut dyn_c = DynColours::new(c);
    let content = gen_replace_dynamic(&mut dyn_c, &p.templates().join("zed.json"), mode)?;
    write(path, &content)
}

fn apply_user_templates(p: &Paths, c: &Colours, mode: &str) -> Res {
    let dir = p.c_config.join("templates");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(());
    };
    let mut dyn_c = DynColours::new(c);
    for e in entries {
        let file = e.map_err(e2s)?.path();
        if file.is_file() {
            let content = gen_replace_dynamic(&mut dyn_c, &file, mode)?;
            write(p.c_state.join("theme").join(file.file_name().expect("dir entry")), &content)?;
        }
    }
    Ok(())
}

fn log(name: &str, r: Res) {
    if let Err(e) = r {
        eprintln!("\x1b[31m:: Error: exception during \"{name}()\": {e}\x1b[0m");
    }
}

/// `theme.apply_colours`: every enabled app theme in parallel, then the post hook. The caller holds
/// the theme lock (see `main.rs`).
pub fn apply_colours(p: &Paths, cfg: &Config, s: &Scheme) -> io::Result<()> {
    cfg.warn_invalid();
    // Validated in precheck(), so these can't fail here
    let empty = Map::new();
    let theme = cfg.section("theme").unwrap_or(&empty);
    let clients = discord_clients(theme).unwrap_or_default();
    let icon = icon_theme(theme, &s.mode).unwrap_or_default();
    let (c, mode, t) = (&s.colours, s.mode.as_str(), p.templates());
    let on = |k: &str| check(theme, k);
    let warp = if mode == "dark" { "darker" } else { "lighter" };
    let icon = icon.as_deref();
    let signaled: [(&str, &str, &str, PathBuf, &str); 3] = [
        ("enableBtop", "apply_btop", "btop.theme", p.config.join("btop/themes/caelestia.theme"), "btop"),
        ("enableHtop", "apply_htop", "htop.theme", p.config.join("htop/htoprc"), "htop"),
        ("enableCava", "apply_cava", "cava.conf", p.config.join("cava/config"), "cava"),
    ];
    let has_signaled = signaled.iter().any(|(k, ..)| on(k));
    thread::scope(|sc| {
        // Write all USR2-reloaded app themes on one worker and send one coalesced `killall -USR2 ...`
        // so its spawn overlaps with the remaining targets and scans /proc only once.
        if has_signaled {
            let enabled: Vec<_> = signaled
                .into_iter()
                .filter(|(k, ..)| on(k))
                .map(|(_, name, template, dest, app)| (name, t.join(template), dest, app))
                .collect();
            sc.spawn(move || {
                let mut apps = Vec::with_capacity(enabled.len());
                let mut first_name = "";
                for (name, template, dest, app) in enabled {
                    let r = apply_simple(c, template, true, dest, None);
                    if r.is_ok() {
                        if first_name.is_empty() {
                            first_name = name;
                        }
                        apps.push(app);
                    }
                    log(name, r);
                }
                if !apps.is_empty() {
                    // Not waited on: killall takes about 4 ms to look through /proc
                    let r = Command::new("killall")
                        .arg("-USR2")
                        .args(&apps)
                        .stderr(Stdio::null())
                        .spawn()
                        .map(drop)
                        .map_err(e2s);
                    log(first_name, r);
                }
            });
        }
        if on("enableHypr") {
            sc.spawn(move || log("apply_hypr", apply_hypr(p, c)));
        }
        if on("enableGtk") {
            sc.spawn(move || log("apply_gtk", apply_gtk(p, c, mode, icon)));
        }
        if on("enableTerm") {
            sc.spawn(move || log("apply_terms", apply_terms(p, &gen_sequences(c))));
        }
        if on("enableDiscord") {
            let clients = &clients;
            sc.spawn(move || log("apply_discord", apply_discord(p, c, clients)));
        }
        // (config key, fn name, template, add '#', destination, extra replacement)
        let simple: [(&str, &str, &str, bool, PathBuf, Option<(&str, &str)>); 5] = [
            (
                "enableSpicetify",
                "apply_spicetify",
                if mode == "dark" { "spicetify-dark.ini" } else { "spicetify-light.ini" },
                false,
                p.config.join("spicetify/Themes/caelestia/color.ini"),
                None,
            ),
            (
                "enablePandora",
                "apply_pandora",
                "pandora.json",
                true,
                p.data.join("PandoraLauncher/themes/caelestia.json"),
                Some(("mode", mode)),
            ),
            ("enableFuzzel", "apply_fuzzel", "fuzzel.ini", false, p.config.join("fuzzel/fuzzel.ini"), None),
            ("enableNvtop", "apply_nvtop", "nvtop.colors", true, p.config.join("nvtop/nvtop.colors"), None),
            (
                "enableWarp",
                "apply_warp",
                "warp.yaml",
                true,
                p.data.join("warp-terminal/themes/caelestia.yaml"),
                Some(("warp_mode", warp)),
            ),
        ];
        for (key, name, template, hash, dest, extra) in simple {
            if on(key) {
                let template = t.join(template);
                sc.spawn(move || log(name, apply_simple(c, template, hash, dest, extra)));
            }
        }
        if on("enableQt") {
            sc.spawn(move || log("apply_qt", apply_qt(p, c, mode, icon)));
        }
        if on("enableChromium") {
            sc.spawn(move || log("apply_chromium", apply_chromium(c)));
        }
        if on("enableZed") {
            sc.spawn(move || log("apply_zed", apply_zed(p, c, mode)));
        }
        // Run user templates on the main thread while worker threads finish
        log("apply_user_templates", apply_user_templates(p, c, mode));
    });

    if let Ok(Some(hook)) = post_hook(theme) {
        Command::new("/bin/sh").arg("-c").arg(hook).envs(scheme_env(s)).stderr(Stdio::null()).status()?;
    }
    Ok(())
}

/// The `SCHEME_*` variables post hooks get.
pub fn scheme_env(s: &Scheme) -> [(&'static str, String); 5] {
    [
        ("SCHEME_NAME", s.name.clone()),
        ("SCHEME_FLAVOUR", s.flavour.clone()),
        ("SCHEME_MODE", s.mode.clone()),
        ("SCHEME_VARIANT", s.variant.clone()),
        ("SCHEME_COLOURS", dumps_map(&s.colours)),
    ]
}
