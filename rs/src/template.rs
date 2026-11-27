//! Template rendering, dynamic colour formatting, and terminal ANSI sequences.

use crate::util::{Colours, char_slice, py_int16, read_text};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io;
use std::path::Path;

pub fn col<'a>(c: &'a Colours, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn colours_iter(c: &Colours) -> impl Iterator<Item = (&str, &str)> {
    c.iter().map(|(k, v)| (k.as_str(), v.as_str().unwrap_or_default()))
}

pub fn gen_conf(c: &Colours) -> String {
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

pub fn gen_lua(c: &Colours) -> String {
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
pub fn gen_discord(c: &Colours, template: &Path) -> io::Result<String> {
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

pub fn gen_replace(c: &Colours, template: &Path, hash: bool) -> io::Result<String> {
    gen_replace_extra(c, template, hash, None)
}

pub fn gen_replace_extra(c: &Colours, template: &Path, hash: bool, extra: Option<(&str, &str)>) -> io::Result<String> {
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
    fn new(hex: &str) -> Result<Self, String> {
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
        Ok(Self { hex: hex_parts, rgb, hsl })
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

    fn write_hex(&self, channels: usize, out: &mut String) {
        match &self.hex {
            HexParts::Ascii(h) => out.push_str(std::str::from_utf8(&h[..channels * 2]).expect("ascii")),
            HexParts::Other(parts) => {
                for p in &parts[..channels] {
                    out.push_str(p);
                }
            }
        }
    }

    fn write_form(&self, form: &str, out: &mut String) -> bool {
        let [r, g, b, a] = self.rgb;
        let [h, s, l] = self.hsl;
        match form {
            "hex" => self.write_hex(3, out),
            "hexalpha" => self.write_hex(4, out),
            "rgb" => _ = write!(out, "rgb({r},{g},{b})"),
            "rgbalpha" => _ = write!(out, "rgba({r},{g},{b},{a})"),
            "red" => _ = write!(out, "{r}"),
            "green" => _ = write!(out, "{g}"),
            "blue" => _ = write!(out, "{b}"),
            "hsl" => _ = write!(out, "hsl({h},{s}%,{l}%)"),
            "hue" => _ = write!(out, "{h}"),
            "saturation" => _ = write!(out, "{s}"),
            "lightness" => _ = write!(out, "{l}"),
            _ => return false,
        }
        true
    }
}

/// Lazy cache of parsed [`Colour`]s for dynamic templates, avoiding parsing unused colours.
pub struct DynColours<'a> {
    c: &'a Colours,
    cache: HashMap<&'a str, Colour>,
}

impl<'a> DynColours<'a> {
    pub fn new(c: &'a Colours) -> Self {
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

pub fn gen_replace_dynamic(dyn_c: &mut DynColours, template: &Path, mode: &str) -> Result<String, String> {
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

pub fn gen_sequences(c: &Colours) -> String {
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
