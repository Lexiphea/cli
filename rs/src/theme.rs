//! App themes: `utils/theme.py` (template engine lives in [`crate::template`]).

use crate::scheme::{Scheme, Stop, fail};
use crate::template::{
    DynColours, col, gen_conf, gen_discord, gen_lua, gen_replace, gen_replace_dynamic, gen_replace_extra, gen_sequences,
};
use crate::util::{
    Colours, Paths, atomic_write, char_slice, dumps, dumps_map, file_name, is_lua_config, new_session, out, py_int16,
    read_text, truthy, warn, which,
};
use serde_json::{Map, Value};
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
        match self.root.get(key) {
            None => Ok(Self::empty_section()),
            Some(Value::Object(m)) => Ok(m),
            Some(_) => Err(fail(format!("cli.json: \"{key}\" must be an object"))),
        }
    }

    fn empty_section() -> &'static Map<String, Value> {
        static EMPTY: OnceLock<Map<String, Value>> = OnceLock::new();
        EMPTY.get_or_init(Map::new)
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

struct SignaledTarget {
    key: &'static str,
    name: &'static str,
    template: &'static str,
    dest: PathBuf,
    app: &'static str,
}

struct SimpleTarget<'a> {
    key: &'static str,
    name: &'static str,
    template: &'static str,
    hash: bool,
    dest: PathBuf,
    extra: Option<(&'static str, &'a str)>,
}

/// `theme.apply_colours`: every enabled app theme in parallel, then the post hook. The caller holds
/// the theme lock (see `main.rs`).
pub fn apply_colours(p: &Paths, cfg: &Config, s: &Scheme) -> io::Result<()> {
    cfg.warn_invalid();
    // Validated in precheck(), so these can't fail here
    let theme = cfg.section("theme").unwrap_or_else(|_| Config::empty_section());
    let clients = discord_clients(theme).unwrap_or_default();
    let icon = icon_theme(theme, &s.mode).unwrap_or_default();
    let (c, mode, templates) = (&s.colours, s.mode.as_str(), p.templates());
    let t = templates.as_path();
    let on = |k: &str| check(theme, k);
    let warp = if mode == "dark" { "darker" } else { "lighter" };
    let icon = icon.as_deref();
    let signaled = [
        SignaledTarget {
            key: "enableBtop",
            name: "apply_btop",
            template: "btop.theme",
            dest: p.config.join("btop/themes/caelestia.theme"),
            app: "btop",
        },
        SignaledTarget {
            key: "enableHtop",
            name: "apply_htop",
            template: "htop.theme",
            dest: p.config.join("htop/htoprc"),
            app: "htop",
        },
        SignaledTarget {
            key: "enableCava",
            name: "apply_cava",
            template: "cava.conf",
            dest: p.config.join("cava/config"),
            app: "cava",
        },
    ];
    let has_signaled = signaled.iter().any(|x| on(x.key));
    thread::scope(|sc| {
        // Write all USR2-reloaded app themes on one worker and send one coalesced `killall -USR2 ...`
        // so its spawn overlaps with the remaining targets and scans /proc only once.
        if has_signaled {
            let enabled: Vec<_> = signaled.into_iter().filter(|x| on(x.key)).collect();
            sc.spawn(move || {
                let mut apps = Vec::with_capacity(enabled.len());
                let mut first_name = "";
                for item in enabled {
                    let r = apply_simple(c, t.join(item.template), true, item.dest, None);
                    if r.is_ok() {
                        if first_name.is_empty() {
                            first_name = item.name;
                        }
                        apps.push(item.app);
                    }
                    log(item.name, r);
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
        let simple = [
            SimpleTarget {
                key: "enableSpicetify",
                name: "apply_spicetify",
                template: if mode == "dark" { "spicetify-dark.ini" } else { "spicetify-light.ini" },
                hash: false,
                dest: p.config.join("spicetify/Themes/caelestia/color.ini"),
                extra: None,
            },
            SimpleTarget {
                key: "enablePandora",
                name: "apply_pandora",
                template: "pandora.json",
                hash: true,
                dest: p.data.join("PandoraLauncher/themes/caelestia.json"),
                extra: Some(("mode", mode)),
            },
            SimpleTarget {
                key: "enableFuzzel",
                name: "apply_fuzzel",
                template: "fuzzel.ini",
                hash: false,
                dest: p.config.join("fuzzel/fuzzel.ini"),
                extra: None,
            },
            SimpleTarget {
                key: "enableNvtop",
                name: "apply_nvtop",
                template: "nvtop.colors",
                hash: true,
                dest: p.config.join("nvtop/nvtop.colors"),
                extra: None,
            },
            SimpleTarget {
                key: "enableWarp",
                name: "apply_warp",
                template: "warp.yaml",
                hash: true,
                dest: p.data.join("warp-terminal/themes/caelestia.yaml"),
                extra: Some(("warp_mode", warp)),
            },
        ];
        for item in simple {
            if on(item.key) {
                let template = t.join(item.template);
                sc.spawn(move || log(item.name, apply_simple(c, template, item.hash, item.dest, item.extra)));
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
