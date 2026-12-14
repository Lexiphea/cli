//! Paths, buffered stdout, Python-compatible JSON output, files and small process helpers.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::hash_map::RandomState;
use std::env;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::hash::BuildHasher;
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// A colour scheme's colours: name -> hex, in file order. Values are always strings.
pub type Colours = Map<String, Value>;

/// The locations `utils/paths.py` resolves from the environment.
pub struct Paths {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub c_config: PathBuf,
    pub c_state: PathBuf,
    pub c_cache: PathBuf,
    pub cli_data: PathBuf,
    pub wallpapers: PathBuf,
}

impl Paths {
    pub fn from_env() -> Self {
        let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
        // Collecting components drops `//`, `/./` and trailing slashes, as pathlib does
        let dir = |var: &str, default: &str| -> PathBuf {
            env::var_os(var).map_or_else(|| home.join(default), |v| Path::new(&v).components().collect())
        };
        let config = dir("XDG_CONFIG_HOME", ".config");
        let data = dir("XDG_DATA_HOME", ".local/share");
        let state = dir("XDG_STATE_HOME", ".local/state");
        let cache = dir("XDG_CACHE_HOME", ".cache");
        let pictures = dir("XDG_PICTURES_DIR", "Pictures");
        let wallpapers = env::var_os("CAELESTIA_WALLPAPERS_DIR")
            .map_or_else(|| pictures.join("Wallpapers"), |v| Path::new(&v).components().collect());
        // Templates and static schemes from this checkout, through a path fixed at build time
        let cli_data = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("src/caelestia/data");
        Paths {
            c_config: config.join("caelestia"),
            c_state: state.join("caelestia"),
            c_cache: cache.join("caelestia"),
            home,
            config,
            data,
            cli_data,
            wallpapers,
        }
    }

    pub fn scheme_path(&self) -> PathBuf {
        self.c_state.join("scheme.json")
    }

    pub fn wall_dir(&self) -> PathBuf {
        self.c_state.join("wallpaper")
    }

    pub fn templates(&self) -> PathBuf {
        self.cli_data.join("templates")
    }
}

// Python block-buffers stdout when it isn't a terminal, so child processes (post hooks) print
// before anything the CLI printed. Mirror that: buffer until exit unless stdout is a terminal.
static OUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn stdout_is_tty() -> bool {
    static TTY: OnceLock<bool> = OnceLock::new();
    *TTY.get_or_init(|| io::stdout().is_terminal())
}

/// `print(s)`.
pub fn out(s: &str) {
    if stdout_is_tty() {
        let mut o = io::stdout().lock();
        let _ = writeln!(o, "{s}");
        let _ = o.flush();
    } else {
        let mut b = OUT.lock().unwrap();
        b.extend_from_slice(s.as_bytes());
        b.push(b'\n');
    }
}

pub fn flush_out() {
    let b = OUT.lock().unwrap();
    let mut o = io::stdout().lock();
    let _ = o.write_all(&b);
    let _ = o.flush();
}

/// `json.dumps(v)`: `", "` and `": "` separators, `ensure_ascii`, insertion order.
pub fn dumps(v: &Value) -> String {
    let mut s = String::with_capacity(256);
    dump(v, &mut s);
    s
}

pub fn dumps_map(m: &Map<String, Value>) -> String {
    let mut s = String::with_capacity(m.len() * 28 + 2);
    dump_map(m, &mut s);
    s
}

pub fn dump_map(m: &Map<String, Value>, s: &mut String) {
    s.push('{');
    for (i, (k, x)) in m.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        dump_str(k, s);
        s.push_str(": ");
        dump(x, s);
    }
    s.push('}');
}

fn dump(v: &Value, s: &mut String) {
    match v {
        Value::Null => s.push_str("null"),
        Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let _ = write!(s, "{n}");
        }
        Value::String(x) => dump_str(x, s),
        Value::Array(a) => {
            s.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                dump(x, s);
            }
            s.push(']');
        }
        Value::Object(m) => dump_map(m, s),
    }
}

pub fn dump_str(x: &str, s: &mut String) {
    s.push('"');
    let bytes = x.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (0x20..=0x7e).contains(&b) && b != b'"' && b != b'\\' {
            i += 1;
            continue;
        }
        if i > start {
            s.push_str(&x[start..i]);
        }
        match b {
            b'"' => {
                s.push_str("\\\"");
                i += 1;
            }
            b'\\' => {
                s.push_str("\\\\");
                i += 1;
            }
            b'\n' => {
                s.push_str("\\n");
                i += 1;
            }
            b'\r' => {
                s.push_str("\\r");
                i += 1;
            }
            b'\t' => {
                s.push_str("\\t");
                i += 1;
            }
            0x08 => {
                s.push_str("\\b");
                i += 1;
            }
            0x0c => {
                s.push_str("\\f");
                i += 1;
            }
            _ => {
                let c = x[i..].chars().next().expect("valid utf-8");
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    let _ = write!(s, "\\u{u:04x}");
                }
                i += c.len_utf8();
            }
        }
        start = i;
    }
    if start < bytes.len() {
        s.push_str(&x[start..]);
    }
    s.push('"');
}

/// Python's `repr()` of a list of strings, as used in notification bodies.
pub fn py_repr_list(items: &[String]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|x| {
            let q = if x.contains('\'') && !x.contains('"') { '"' } else { '\'' };
            let mut s = String::from(q);
            for c in x.chars() {
                match c {
                    '\\' => s.push_str("\\\\"),
                    '\n' => s.push_str("\\n"),
                    '\r' => s.push_str("\\r"),
                    '\t' => s.push_str("\\t"),
                    c if c == q => {
                        s.push('\\');
                        s.push(c);
                    }
                    c if c < ' ' || c == '\x7f' => s.push_str(&format!("\\x{:02x}", c as u32)),
                    c => s.push(c),
                }
            }
            s.push(q);
            s
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

/// `int(s, 16)` for the short slices the CLI parses: surrounding whitespace and a sign are allowed.
pub fn py_int16(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = i64::from_str_radix(digits, 16).ok()?;
    Some(if neg { -v } else { v })
}

/// Python `s[a:b]` on characters.
pub fn char_slice(s: &str, a: usize, b: usize) -> String {
    s.chars().skip(a).take(b.saturating_sub(a)).collect()
}

/// `Path.read_text()`: UTF-8 with universal newlines.
pub fn read_text(p: &Path) -> io::Result<String> {
    let s = String::from_utf8(fs::read(p)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s })
}

/// Fast xorshift64* PRNG seeded once per thread from std's random hasher keys; no RNG crate needed.
fn rand_u64() -> u64 {
    thread_local! {
        static STATE: Cell<u64> = Cell::new(RandomState::new().hash_one(0u8).max(1));
    }
    STATE.with(|s| {
        let mut x = s.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        s.set(x);
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    })
}

pub fn rand_below(n: usize) -> usize {
    (rand_u64() % n as u64) as usize
}

/// `paths.atomic_write`: a 0600 temporary file in the same dir, renamed over `path`.
pub fn atomic_write(path: &Path, content: impl AsRef<[u8]>) -> io::Result<()> {
    atomic_write_open(path, content).map(drop)
}

/// Keep a handle to the published file even if another process immediately replaces it.
pub fn atomic_write_open(path: &Path, content: impl AsRef<[u8]>) -> io::Result<File> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let pid = process::id();
    let mut created_dir = false;
    let (tmp, mut f) = loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!("tmp.{pid}.{seq}"));
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound && !created_dir => {
                fs::create_dir_all(dir)?;
                created_dir = true;
            }
            Err(e) => return Err(e),
        }
    };
    let r = f.write_all(content.as_ref()).and_then(|_| fs::rename(&tmp, path));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r.map(|()| f)
}

/// `paths.compute_hash`: sha256 hex of a file's contents.
pub fn hash_file(p: &Path) -> io::Result<String> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 32768];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize]);
        out.push(LUT[(b & 0x0f) as usize]);
    }
    // SAFETY: LUT contains only ASCII hex digits
    unsafe { String::from_utf8_unchecked(out) }
}

/// Remember the digest until the file's inode, size, mtime or ctime changes. The caller
/// can reject an uncached file before hashing it, without slowing down cache hits.
pub fn hash_file_cached(memo: &Path, p: &Path, compute: impl FnOnce() -> io::Result<String>) -> io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(p)?;
    let stamp = format!(
        "{} {} {} {}.{} {}.{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    );
    let key_for = |path: &Path| memo.join(hex(&Sha256::digest(path.as_os_str().as_encoded_bytes())));
    let lookup = |key: &Path| {
        let s = fs::read_to_string(key).ok()?;
        let (st, h) = s.rsplit_once(' ')?;
        (st == stamp && h.len() == 64).then(|| h.to_owned())
    };
    let absolute = std::path::absolute(p)?;
    let mut key = key_for(&absolute);
    if let Some(hash) = lookup(&key) {
        return Ok(hash);
    }
    // Setting a wallpaper resolves symlinks. Share that key on a preview or
    // filter miss without making ordinary cache hits resolve every component.
    if let Ok(resolved) = fs::canonicalize(p)
        && resolved != absolute
    {
        key = key_for(&resolved);
        if let Some(hash) = lookup(&key) {
            return Ok(hash);
        }
    }
    // Stamped before reading, so a file changed mid-hash is hashed again next time
    let h = compute()?;
    let _ = atomic_write(&key, format!("{stamp} {h}"));
    Ok(h)
}

/// `shutil.which(cmd) is not None`.
pub fn which(cmd: &str) -> bool {
    executable(cmd).is_some()
}

pub fn executable(cmd: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin".into());
    env::split_paths(&path)
        .map(|d| d.join(cmd))
        .find(|p| fs::metadata(p).is_ok_and(|m| !m.is_dir() && m.permissions().mode() & 0o111 != 0))
}

/// `notify-send -a caelestia-cli ...`, waiting for it and failing on error. Returns its trimmed stdout
/// (the notification id with `-p`, or the chosen action).
pub fn notify(args: &[String]) -> io::Result<String> {
    let o = Command::new("notify-send")
        .arg("-a")
        .arg("caelestia-cli")
        .args(args)
        .stdout(Stdio::piped())
        .spawn()?
        .wait_with_output()?;
    if !o.status.success() {
        return Err(io::Error::other(format!("notify-send failed: {}", o.status)));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// A yellow `:: Warning: msg` on stdout.
pub fn warn(msg: &str) {
    out(&format!("\x1b[33m:: Warning: {msg}\x1b[0m"));
}

/// Python's `start_new_session=True`: the child calls `setsid()` before exec.
pub fn new_session(cmd: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    // SAFETY: setsid() is async-signal-safe and touches no Rust state between fork and exec
    unsafe {
        cmd.pre_exec(|| {
            setsid();
            Ok(())
        })
    }
}

/// `hypr.message(msg)` with `is_json=True`.
pub fn hypr_json(msg: &str) -> io::Result<Value> {
    let var = |k: &str| env::var(k).unwrap_or_else(|_| "None".into());
    let sock = format!("{}/hypr/{}/.socket.sock", var("XDG_RUNTIME_DIR"), var("HYPRLAND_INSTANCE_SIGNATURE"));
    let mut s = UnixStream::connect(sock)?;
    s.write_all(format!("j/{msg}").as_bytes())?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf)?;
    serde_json::from_slice(&buf).map_err(io::Error::other)
}

/// `hypr.is_lua_config()`, cached; any failure means "not Lua".
pub fn is_lua_config() -> bool {
    static LUA: OnceLock<bool> = OnceLock::new();
    *LUA.get_or_init(|| {
        hypr_json("status").is_ok_and(|v| v.get("configProvider").and_then(Value::as_str) == Some("lua"))
    })
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// Send a POSIX signal to `pid`. Returns whether `kill(2)` succeeded.
pub fn kill_pid(pid: i32, sig: i32) -> bool {
    // SAFETY: kill(2) is a plain libc syscall with no Rust invariants.
    unsafe { kill(pid, sig) == 0 }
}

/// Whether `pid` is still a live (non-zombie) process.
pub fn pid_alive(pid: i32) -> bool {
    const EPERM: i32 = 1;
    // SAFETY: signal 0 only checks process existence without delivering a signal.
    let exists = unsafe { kill(pid, 0) == 0 } || io::Error::last_os_error().raw_os_error() == Some(EPERM);
    if !exists {
        return false;
    }
    // Treat zombies as exited: `/proc/<pid>/stat` has `) Z ` after the comm field.
    let Ok(stat) = fs::read(format!("/proc/{pid}/stat")) else {
        return false;
    };
    !stat.iter().rposition(|&b| b == b')').is_some_and(|i| stat.get(i + 2) == Some(&b'Z'))
}

/// Find live PIDs whose `/proc/<pid>/cmdline` `argv[0]` basename equals `name` (skipping self).
pub fn pids_by_name(name: &str) -> Vec<i32> {
    let self_pid = process::id() as i32;
    let target = name.as_bytes();
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut pids = Vec::new();
    for e in entries.flatten() {
        let fname = e.file_name();
        let Some(pid) = fname.to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let Ok(cmdline) = fs::read(e.path().join("cmdline")) else {
            continue;
        };
        let argv0 = cmdline.split(|&b| b == 0).next().unwrap_or_default();
        let base = argv0.rsplit(|&b| b == b'/').next().unwrap_or(argv0);
        if base == target {
            pids.push(pid);
        }
    }
    pids
}

/// Local wall-clock timestamp formatted as `YYYYMMDD_HH-MM-SS` (matching `date +%Y%m%d_%H-%M-%S`),
/// via libc `time`/`localtime_r`/`strftime` without spawning `date`.
pub fn local_timestamp() -> io::Result<String> {
    use std::ffi::c_char;
    unsafe extern "C" {
        fn time(tloc: *mut i64) -> i64;
        fn localtime_r(timep: *const i64, result: *mut u8) -> *mut u8;
        fn strftime(s: *mut c_char, max: usize, format: *const c_char, tm: *const u8) -> usize;
    }
    // Opaque aligned storage larger than `struct tm` on all Linux targets (56 bytes on x86_64 glibc).
    let mut tm = [0u64; 16];
    let mut buf = [0u8; 32];
    // SAFETY: libc initializes `tm` via `localtime_r` and writes a NUL-terminated string into `buf`.
    let n = unsafe {
        let now = time(std::ptr::null_mut());
        if localtime_r(&now, tm.as_mut_ptr().cast()).is_null() {
            return Err(io::Error::last_os_error());
        }
        strftime(buf.as_mut_ptr().cast(), buf.len(), c"%Y%m%d_%H-%M-%S".as_ptr(), tm.as_ptr().cast())
    };
    if n == 0 {
        return Err(io::Error::other("strftime failed"));
    }
    String::from_utf8(buf[..n].to_vec()).map_err(io::Error::other)
}

/// UTF-8 file name of a path, as Python would give it (non-UTF-8 names aren't supported).
pub fn file_name(p: &Path) -> Option<&str> {
    p.file_name().and_then(OsStr::to_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_timestamp_matches_date_format() {
        let ts = local_timestamp().expect("timestamp");
        // YYYYMMDD_HH-MM-SS (17 ASCII bytes)
        assert_eq!(ts.len(), 17);
        assert_eq!(&ts[8..9], "_");
        assert_eq!(&ts[11..12], "-");
        assert_eq!(&ts[14..15], "-");
        assert!(ts.bytes().enumerate().all(|(i, b)| matches!(i, 8 | 11 | 14) || b.is_ascii_digit()));
    }

    #[test]
    fn pid_alive_self_and_reaped_child() {
        assert!(pid_alive(process::id() as i32));
        let mut child = Command::new("/usr/bin/true").spawn().expect("spawn true");
        let pid = child.id() as i32;
        let _ = child.wait();
        assert!(!pid_alive(pid));
    }
}
