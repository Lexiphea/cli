//! Dynamic colour schemes from an image, ported from `utils/material/` in the Python CLI: the
//! Material scheme for the image's best colour, plus terminal, Catppuccin-named and KDE colours
//! harmonised to it.

use crate::scheme::as_colours;
use crate::util::{Colours, atomic_write, dumps_map, hash_file};
use image::RgbImage;
use material_colors::blend::cam16_ucs;
use material_colors::color::Rgb;
use material_colors::dynamic_color::{DynamicScheme, Platform, Role, SpecVersion, Variant};
use material_colors::hct::Hct;
use material_colors::quantize::{Quantizer, QuantizerCelebi};
use std::fs;
use std::io;
use std::path::Path;

/// The cached scheme for `image`, generating (and caching) it on a miss.
pub fn for_image(
    c_cache: &Path,
    image: &Path,
    variant: &str,
    flavour: &str,
    mode: &str,
    decoded: Option<&RgbImage>,
    known_hash: Option<&str>,
) -> io::Result<Colours> {
    let hash_owned;
    let hash = match known_hash {
        Some(h) => h,
        None => {
            hash_owned = hash_file(image)?;
            &hash_owned
        }
    };
    let base = c_cache.join("schemes").join(hash);
    let cache = base.join(variant).join(flavour).join(mode).with_extension("json");
    if let Some(c) = fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str(&t).ok()).and_then(as_colours) {
        return Ok(c);
    }
    let score = base.join("score.json");
    let primary = match fs::read_to_string(&score).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
        Some(argb) => Hct::new(Rgb::from_u32(argb)),
        None => {
            let owned;
            let pixels = match decoded {
                Some(p) => p,
                None => {
                    owned = image::open(image).map_err(io::Error::other)?.into_rgb8();
                    &owned
                }
            };
            let primary = best_colour(pixels.pixels().map(|p| Rgb::new(p[0], p[1], p[2])).collect());
            atomic_write(&score, Rgb::from(primary).as_argb_u32().to_string())?;
            primary
        }
    };
    let colours = scheme(primary, variant, flavour, mode == "light");
    atomic_write(&cache, dumps_map(&colours))?;
    Ok(colours)
}

/// Python's `round()`: halves go to the even neighbour.
fn round(x: f64) -> f64 {
    x.round_ties_even()
}

/// `score.Score.score` (filtering off): the most suitable source colour among the image's 128
/// quantised colours.
fn best_colour(pixels: Vec<Rgb>) -> Hct {
    const TARGET_CHROMA: f64 = 48.0;
    // Python iterates the quantiser's dict, which is sorted by colour; the stable sort keeps that for ties
    let mut counts: Vec<(Rgb, u32)> = QuantizerCelebi::quantize(&pixels, 128).color_to_count.into_iter().collect();
    counts.sort_by_key(|(rgb, _)| *rgb);

    let hcts: Vec<Hct> = counts.iter().map(|(rgb, _)| Hct::new(*rgb)).collect();
    let mut hue_population = [0u64; 360];
    for (hct, (_, count)) in hcts.iter().zip(&counts) {
        hue_population[hct.get_hue() as usize] += u64::from(*count);
    }
    let total: u64 = hue_population.iter().sum();
    let mut excited = [0f64; 360];
    for (hue, population) in hue_population.iter().enumerate() {
        let proportion = *population as f64 / total as f64;
        for i in hue as i64 - 14..hue as i64 + 16 {
            excited[i.rem_euclid(360) as usize] += proportion;
        }
    }

    let mut scored: Vec<(Hct, f64)> = hcts
        .into_iter()
        .map(|hct| {
            let proportion = excited[(round(hct.get_hue()) as i64).rem_euclid(360) as usize];
            let chroma = hct.get_chroma();
            let weight = if chroma < TARGET_CHROMA { 0.1 } else { 0.3 };
            (hct, proportion * 100.0 * 0.7 + (chroma - TARGET_CHROMA) * weight)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));

    // Python recurses forever when nothing passes (an all-black image); take the top colour instead
    let primary = (0..=20)
        .rev()
        .find_map(|cutoff| {
            let c = f64::from(cutoff);
            scored.iter().find(|(h, _)| h.get_chroma() > c && h.get_tone() > c * 3.0).map(|(h, _)| *h)
        })
        .unwrap_or(scored[0].0);
    fix_if_disliked(primary)
}

/// `DislikeAnalyzer.fix_if_disliked`, with Python's rounding.
fn fix_if_disliked(hct: Hct) -> Hct {
    let (h, c, t) = (round(hct.get_hue()), round(hct.get_chroma()), round(hct.get_tone()));
    if (90.0..=111.0).contains(&h) && c > 16.0 && t < 65.0 {
        Hct::from(hct.get_hue(), hct.get_chroma(), 70.0)
    } else {
        hct
    }
}

/// The Material colours, in the order Python's `MaterialDynamicColors.all_colors` lists them.
const MATERIAL: [(&str, Role); 59] = {
    use Role::*;
    [
        ("background", Background),
        ("onBackground", OnBackground),
        ("surface", Surface),
        ("surfaceDim", SurfaceDim),
        ("surfaceBright", SurfaceBright),
        ("surfaceContainerLowest", SurfaceContainerLowest),
        ("surfaceContainerLow", SurfaceContainerLow),
        ("surfaceContainer", SurfaceContainer),
        ("surfaceContainerHigh", SurfaceContainerHigh),
        ("surfaceContainerHighest", SurfaceContainerHighest),
        ("onSurface", OnSurface),
        ("surfaceVariant", SurfaceVariant),
        ("onSurfaceVariant", OnSurfaceVariant),
        ("outline", Outline),
        ("outlineVariant", OutlineVariant),
        ("inverseSurface", InverseSurface),
        ("inverseOnSurface", InverseOnSurface),
        ("shadow", Shadow),
        ("scrim", Scrim),
        ("surfaceTint", SurfaceTint),
        ("primary", Primary),
        ("primaryDim", PrimaryDim),
        ("onPrimary", OnPrimary),
        ("primaryContainer", PrimaryContainer),
        ("onPrimaryContainer", OnPrimaryContainer),
        ("inversePrimary", InversePrimary),
        ("primaryFixed", PrimaryFixed),
        ("primaryFixedDim", PrimaryFixedDim),
        ("onPrimaryFixed", OnPrimaryFixed),
        ("onPrimaryFixedVariant", OnPrimaryFixedVariant),
        ("secondary", Secondary),
        ("secondaryDim", SecondaryDim),
        ("onSecondary", OnSecondary),
        ("secondaryContainer", SecondaryContainer),
        ("onSecondaryContainer", OnSecondaryContainer),
        ("secondaryFixed", SecondaryFixed),
        ("secondaryFixedDim", SecondaryFixedDim),
        ("onSecondaryFixed", OnSecondaryFixed),
        ("onSecondaryFixedVariant", OnSecondaryFixedVariant),
        ("tertiary", Tertiary),
        ("tertiaryDim", TertiaryDim),
        ("onTertiary", OnTertiary),
        ("tertiaryContainer", TertiaryContainer),
        ("onTertiaryContainer", OnTertiaryContainer),
        ("tertiaryFixed", TertiaryFixed),
        ("tertiaryFixedDim", TertiaryFixedDim),
        ("onTertiaryFixed", OnTertiaryFixed),
        ("onTertiaryFixedVariant", OnTertiaryFixedVariant),
        ("error", Error),
        ("errorDim", ErrorDim),
        ("onError", OnError),
        ("errorContainer", ErrorContainer),
        ("onErrorContainer", OnErrorContainer),
        ("primaryPaletteKeyColor", PrimaryPaletteKeyColor),
        ("secondaryPaletteKeyColor", SecondaryPaletteKeyColor),
        ("tertiaryPaletteKeyColor", TertiaryPaletteKeyColor),
        ("neutralPaletteKeyColor", NeutralPaletteKeyColor),
        ("neutralVariantPaletteKeyColor", NeutralVariantPaletteKeyColor),
        ("errorPaletteKeyColor", ErrorPaletteKeyColor),
    ]
};

/// Old names for the palette key colours. In Python they are the same objects as the new names.
const ALIASES: [(&str, &str); 5] = [
    ("primary_paletteKeyColor", "primaryPaletteKeyColor"),
    ("secondary_paletteKeyColor", "secondaryPaletteKeyColor"),
    ("tertiary_paletteKeyColor", "tertiaryPaletteKeyColor"),
    ("neutral_paletteKeyColor", "neutralPaletteKeyColor"),
    ("neutral_variant_paletteKeyColor", "neutralVariantPaletteKeyColor"),
];

const LIGHT_TERM: [u32; 16] = [
    0xFDF9F3, 0xFF6188, 0xA9DC76, 0xFC9867, 0xFFD866, 0xF47FD4, 0x78DCE8, 0x333034, 0x121212, 0xFF6188, 0xA9DC76,
    0xFC9867, 0xFFD866, 0xF47FD4, 0x78DCE8, 0x333034,
];
const DARK_TERM: [u32; 16] = [
    0x282828, 0xCC241D, 0x98971A, 0xD79921, 0x458588, 0xB16286, 0x689D6A, 0xA89984, 0x928374, 0xFB4934, 0xB8BB26,
    0xFABD2F, 0x83A598, 0xD3869B, 0x8EC07C, 0xEBDBB2,
];
const NAMED: [&str; 14] = [
    "rosewater",
    "flamingo",
    "pink",
    "mauve",
    "red",
    "maroon",
    "peach",
    "yellow",
    "green",
    "teal",
    "sky",
    "sapphire",
    "blue",
    "lavender",
];
const LIGHT_NAMED: [u32; 14] = [
    0xdc8a78, 0xdd7878, 0xea76cb, 0x8839ef, 0xd20f39, 0xe64553, 0xfe640b, 0xdf8e1d, 0x40a02b, 0x179299, 0x04a5e5,
    0x209fb5, 0x1e66f5, 0x7287fd,
];
const DARK_NAMED: [u32; 14] = [
    0xf5e0dc, 0xf2cdcd, 0xf5c2e7, 0xcba6f7, 0xf38ba8, 0xeba0ac, 0xfab387, 0xf9e2af, 0xa6e3a1, 0x94e2d5, 0x89dceb,
    0x74c7ec, 0x89b4fa, 0xb4befe,
];
const TERM_NAMES: [&str; 16] = [
    "term0", "term1", "term2", "term3", "term4", "term5", "term6", "term7", "term8", "term9", "term10", "term11",
    "term12", "term13", "term14", "term15",
];
const KDE: [(&str, &str, u32); 5] = [
    ("klink", "klinkSelection", 0x2980b9),
    ("kvisited", "kvisitedSelection", 0x9b59b6),
    ("knegative", "knegativeSelection", 0xda4453),
    ("kneutral", "kneutralSelection", 0xf67400),
    ("kpositive", "kpositiveSelection", 0x27ae60),
];

fn hct(rgb: u32) -> Hct {
    Hct::new(Rgb::from_u32(rgb))
}

fn lighten(c: Hct, amount: f64) -> Hct {
    let diff = (100.0 - c.get_tone()) * amount;
    Hct::from(c.get_hue(), c.get_chroma() + diff / 5.0, c.get_tone() + diff)
}

fn darken(c: Hct, amount: f64) -> Hct {
    let diff = c.get_tone() * amount;
    Hct::from(c.get_hue(), c.get_chroma() - diff / 5.0, c.get_tone() - diff)
}

fn grayscale(c: Hct, light: bool) -> Hct {
    let mut c = if light { darken(c, 0.35) } else { lighten(c, 0.65) };
    c.set_chroma(0.0);
    c
}

fn mix(a: Hct, b: Hct, w: f64) -> Hct {
    Hct::new(cam16_ucs(a.into(), b.into(), w))
}

/// `Python sanitize_degrees_double`: `x % 360.0`, which is never negative.
fn sanitize(x: f64) -> f64 {
    let r = x % 360.0;
    if r < 0.0 { r + 360.0 } else { r }
}

/// Rotate `from`'s hue up to 80% of the way to `to`'s (at most 100 degrees), scaling its tone.
fn harmonize(from: Hct, to: Hct, tone_boost: f64) -> Hct {
    let (a, b) = (from.get_hue(), to.get_hue());
    let difference = 180.0 - ((a - b).abs() - 180.0).abs();
    let rotation = (difference * 0.8).min(100.0);
    let direction = if sanitize(b - a) <= 180.0 { 1.0 } else { -1.0 };
    Hct::from(sanitize(a + rotation * direction), from.get_chroma(), from.get_tone() * (1.0 + tone_boost))
}

/// An insertion-ordered name -> colour list, like the Python dict, with static keys and no O(N^2) inserts.
struct Named(Vec<(&'static str, Hct)>);

impl Named {
    fn get(&self, name: &str) -> Hct {
        self.0.iter().find(|(n, _)| *n == name).expect("known colour").1
    }

    fn push(&mut self, name: &'static str, c: Hct) {
        self.0.push((name, c));
    }

    fn update(&mut self, name: &str, f: impl FnOnce(Hct) -> Hct) {
        let entry = self.0.iter_mut().find(|(n, _)| *n == name).expect("known colour");
        entry.1 = f(entry.1);
    }
}

fn hex6(rgb: u32) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let bytes = [
        LUT[((rgb >> 20) & 0xf) as usize],
        LUT[((rgb >> 16) & 0xf) as usize],
        LUT[((rgb >> 12) & 0xf) as usize],
        LUT[((rgb >> 8) & 0xf) as usize],
        LUT[((rgb >> 4) & 0xf) as usize],
        LUT[(rgb & 0xf) as usize],
    ];
    // SAFETY: LUT contains only ASCII hex digits
    unsafe { String::from_utf8_unchecked(bytes.to_vec()) }
}

/// `generator.gen_scheme`.
fn scheme(primary: Hct, variant: &str, flavour: &str, light: bool) -> Colours {
    let mono = variant == "monochrome";
    let v = match variant {
        "content" => Variant::Content,
        "expressive" => Variant::Expressive,
        "fidelity" => Variant::Fidelity,
        "fruitsalad" => Variant::FruitSalad,
        "monochrome" => Variant::Monochrome,
        "neutral" => Variant::Neutral,
        "rainbow" => Variant::Rainbow,
        "tonalspot" => Variant::TonalSpot,
        _ => Variant::Vibrant,
    };
    // As in Python: spec 2025, which only Expressive, Vibrant, TonalSpot and Neutral use; the rest
    // fall back to 2021
    let s = DynamicScheme::from_spec(primary, v, !light, Some(0.0), Platform::Phone, SpecVersion::Spec2025);
    let mut entries = Vec::with_capacity(116);
    for (n, role) in MATERIAL {
        entries.push((n, role.color().get_hct(&s)));
    }
    let mut c = Named(entries);
    for (old, new) in ALIASES {
        c.push(old, c.get(new));
    }

    let key = c.get("primary_paletteKeyColor");
    let fit = |hct: Hct, boost: f64| if mono { grayscale(hct, light) } else { harmonize(hct, key, boost) };
    let term_start = c.0.len();
    for (i, rgb) in (if light { LIGHT_TERM } else { DARK_TERM }).into_iter().enumerate() {
        let boost = if i < 8 { 0.35 } else { 0.2 };
        c.push(TERM_NAMES[i], fit(hct(rgb), if light { -boost } else { boost }));
    }
    for (name, rgb) in NAMED.iter().zip(if light { LIGHT_NAMED } else { DARK_NAMED }) {
        c.push(name, fit(hct(rgb), if light { -0.2 } else { 0.05 }));
    }
    let (primary, selection) = (c.get("primary"), c.get("onPrimaryFixedVariant"));
    for (name, sel_name, rgb) in KDE {
        let base = hct(rgb);
        let gray = |h: Hct| if mono { grayscale(h, light) } else { h };
        c.push(name, gray(harmonize(base, primary, 0.1)));
        c.push(sel_name, gray(harmonize(base, selection, 0.1)));
    }

    if variant == "neutral" {
        let less = |mut h: Hct| {
            h.set_chroma(h.get_chroma() - 15.0);
            h
        };
        for i in 0..c.0.len() {
            // An alias shares its object with the new name, so Python takes 15 off that object twice
            match ALIASES.iter().find(|(old, _)| *old == c.0[i].0) {
                Some((_, new)) => {
                    c.update(new, less);
                    c.0[i].1 = c.get(new);
                }
                None => c.0[i].1 = less(c.0[i].1),
            }
        }
    }

    let hard = flavour == "hard";
    let soften = |h: Hct, dark: f64| if light { lighten(h, 0.4) } else { darken(h, dark) };
    if hard {
        for (n, h) in &mut c.0 {
            if *n == "background" || n.starts_with("surface") {
                *h = soften(*h, 0.8);
            }
        }
        c.0[term_start].1 = soften(c.0[term_start].1, 0.9);
    }

    // Deprecated names
    let (on_bg, on_surf_var, outline, surface) =
        (c.get("onBackground"), c.get("onSurfaceVariant"), c.get("outline"), c.get("surface"));
    c.push("text", on_bg);
    c.push("subtext1", on_surf_var);
    c.push("subtext0", outline);
    for (name, w) in [
        ("overlay2", 0.86),
        ("overlay1", 0.71),
        ("overlay0", 0.57),
        ("surface2", 0.43),
        ("surface1", 0.29),
        ("surface0", 0.14),
    ] {
        let mixed = mix(surface, outline, w);
        c.push(name, if hard { soften(mixed, 0.8) } else { mixed });
    }
    for (name, h) in [("base", surface), ("mantle", darken(surface, 0.03)), ("crust", darken(surface, 0.05))] {
        c.push(name, if hard { soften(h, 0.9) } else { h });
    }

    let mut out = Colours::with_capacity(c.0.len() + 4);
    for (n, h) in c.0 {
        out.insert(n.to_owned(), hex6(Rgb::from(h).as_u32()).into());
    }
    let success: [(&str, &str); 4] = if light {
        [
            ("success", "4F6354"),
            ("onSuccess", "FFFFFF"),
            ("successContainer", "D1E8D5"),
            ("onSuccessContainer", "0C1F13"),
        ]
    } else {
        [
            ("success", "B5CCBA"),
            ("onSuccess", "213528"),
            ("successContainer", "374B3E"),
            ("onSuccessContainer", "D1E9D6"),
        ]
    };
    for (n, v) in success {
        out.insert(n.into(), v.into());
    }
    out
}
