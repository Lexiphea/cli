//! Fast path for Quickshell 0.3's local QDataStream protocol (ipccommand.hpp,
//! io/ipccomm.cpp and core/instanceinfo.cpp). Let qs handle other layouts and
//! ambiguous selections. Only the metadata query is safe to retry.

use crate::util::{Paths, executable, out};
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const QUERY: u8 = 2;
const CALL: u8 = 3;
const TARGET_LIST: u8 = 4;
const FUNCTION: u8 = 6;
const COMPLETED: u8 = 5;

// Qt stores the byte length followed by UTF-16BE code units. Null QStrings
// use a length of 0xffffffff and print the same as empty ones.
fn put_string(buf: &mut Vec<u8>, s: &str) {
    let start = buf.len();
    buf.extend([0; 4]);
    buf.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
    let len = (buf.len() - start - 4) as u32;
    buf[start..start + 4].copy_from_slice(&len.to_be_bytes());
}

fn number(data: &mut &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(data.split_off(..4)?.try_into().ok()?))
}

fn string(data: &mut &[u8]) -> Option<String> {
    let len = number(data)?;
    if len == u32::MAX {
        return Some(String::new());
    }
    let (pairs, tail) = data.split_off(..len as usize)?.as_chunks::<2>();
    if !tail.is_empty() {
        return None;
    }
    let units = pairs.iter().copied().map(u16::from_be_bytes);
    char::decode_utf16(units).collect::<Result<String, _>>().ok()
}

fn matches_instance(mut data: &[u8], config: &Path, pid: u32, display: &str) -> Option<bool> {
    string(&mut data)?; // instance id
    let path = string(&mut data)?;
    string(&mut data)?; // shell id
    string(&mut data)?; // application id
    // Local QDateTime: Julian day, milliseconds since midnight, Qt::LocalTime.
    if data.split_off(..13)?[12] != 0 || number(&mut data)? != pid {
        return None;
    }
    let connection = string(&mut data)?;
    data.is_empty().then_some(Path::new(&path) == config && connection == display)
}

fn socket(p: &Paths) -> Option<PathBuf> {
    let base = p.config.join("quickshell");
    let config = base.join("caelestia/shell.qml");
    if !config.is_file()
        || base.join("shell.qml").is_file()
        || base.join("manifest.conf").is_file()
        || env::var_os("QS_CONFIG_PATH").is_some()
        || env::var_os("QS_MANIFEST").is_some()
    {
        return None;
    }
    let display = env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty())?;
    let display = format!("wayland/{display}");
    let qs = executable("qs")?.canonicalize().ok()?;
    let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join("quickshell/by-pid");
    let mut found = None;
    for entry in fs::read_dir(runtime).ok()? {
        let entry = entry.ok()?;
        let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
        // Quickshell keeps dead instances for log inspection.
        let Ok(exe) = fs::read_link(format!("/proc/{pid}/exe")) else { continue };
        // Resolve the by-pid symlink once so a PID reused between the query
        // and the call cannot redirect the call to a different instance.
        let dir = fs::canonicalize(entry.path()).ok()?;
        let lock = fs::read(dir.join("instance.lock")).ok()?;
        if matches_instance(&lock, &config, pid, &display)? {
            if exe != qs || found.is_some() {
                return None;
            }
            found = Some(dir.join("ipc.sock"));
        }
    }
    found
}

fn request(tag: u8, target: &str, function: &str) -> Vec<u8> {
    let mut buf = vec![tag];
    put_string(&mut buf, target);
    put_string(&mut buf, function);
    buf
}

// Quickshell closes the connection after each synchronous response.
fn exchange(mut socket: UnixStream, buf: &[u8]) -> io::Result<Vec<u8>> {
    const MAX_REPLY: u64 = 16 * 1024 * 1024;
    socket.write_all(buf)?;
    let mut reply = Vec::new();
    socket.take(MAX_REPLY + 1).read_to_end(&mut reply)?;
    if reply.len() as u64 > MAX_REPLY {
        return Err(io::Error::other("shell reply exceeds 16 MiB"));
    }
    Ok(reply)
}

fn query(path: &Path, target: &str, name: &str) -> Option<Vec<u8>> {
    let socket = UnixStream::connect(path).ok()?;
    socket.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    exchange(socket, &request(QUERY, target, name)).ok()
}

fn completed(reply: &[u8]) -> Option<Option<String>> {
    let [COMPLETED, void @ (0 | 1), rest @ ..] = reply else { return None };
    let mut rest = rest;
    let value = string(&mut rest)?;
    rest.is_empty().then_some((*void == 0).then_some(value))
}

struct Function {
    name: String,
    ret: String,
    params: Vec<(String, String)>,
}

fn function(data: &mut &[u8]) -> Option<Function> {
    let name = string(data)?;
    let ret = string(data)?;
    let mut params = Vec::new();
    for _ in 0..number(data)? {
        params.push((string(data)?, string(data)?));
    }
    Some(Function { name, ret, params })
}

/// None means no call has been sent. Probe the function first to verify the
/// protocol and leave argument conversion and diagnostics to qs.
pub(super) fn call(p: &Paths, message: &[String]) -> Option<io::Result<()>> {
    let [target, name, args @ ..] = message else { return None };
    if target.is_empty() || name.is_empty() {
        return None;
    }
    call_at(&socket(p)?, target, name, args)
}

fn call_at(path: &Path, target: &str, name: &str, args: &[String]) -> Option<io::Result<()>> {
    let definition = query(path, target, name)?;
    let mut data = definition.strip_prefix(&[FUNCTION])?;
    let remote = function(&mut data)?;
    if !data.is_empty()
        || remote.name != name
        || remote.params.len() != args.len()
        || remote.params.iter().any(|(_, ty)| ty != "string")
    {
        return None;
    }
    let mut buf = request(CALL, target, name);
    buf.extend((args.len() as u32).to_be_bytes());
    for arg in args {
        put_string(&mut buf, arg);
    }
    let socket = UnixStream::connect(path).ok()?;
    // A toggle may already have taken effect even if the reply is lost.
    Some(exchange(socket, &buf).and_then(|reply| {
        if let Some(value) = completed(&reply).ok_or_else(|| io::Error::other("invalid call response"))? {
            out(&value);
        }
        Ok(())
    }))
}

pub(super) fn show(p: &Paths) -> Option<String> {
    format_targets(&query(&socket(p)?, "", "")?)
}

fn format_targets(reply: &[u8]) -> Option<String> {
    let mut data = reply.strip_prefix(&[TARGET_LIST])?;
    let mut lines = Vec::new();
    for _ in 0..number(&mut data)? {
        lines.push(format!("target {}", string(&mut data)?));
        for _ in 0..number(&mut data)? {
            let Function { name, ret, params } = function(&mut data)?;
            let params: Vec<_> = params.into_iter().map(|(name, ty)| format!("{name}: {ty}")).collect();
            lines.push(format!("  function {name}({}): {ret}", params.join(", ")));
        }
        // Caelestia exposes functions only. Let qs format any properties or signals.
        if number(&mut data)? != 0 || number(&mut data)? != 0 {
            return None;
        }
    }
    (data.is_empty() && !lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn qt_strings_and_completion() {
        let mut buf = vec![COMPLETED, 0];
        put_string(&mut buf, "A🌿");
        assert_eq!(&buf[2..], &[0, 0, 0, 6, 0, 65, 0xd8, 0x3c, 0xdf, 0x3f]);
        assert_eq!(completed(&buf), Some(Some("A🌿".into())));
        assert_eq!(completed(&[COMPLETED, 0, 0, 0, 0, 0]), Some(Some(String::new())));
        assert_eq!(completed(&[COMPLETED, 1, 255, 255, 255, 255]), Some(None));
        assert_eq!(completed(&buf[..buf.len() - 1]), None);
        assert_eq!(completed(&[COMPLETED, 0, 0, 0, 0, 1, 0]), None);
        assert_eq!(completed(&[6, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn instance_requires_matching_config_pid_and_display() {
        let config = Path::new("/config/caelestia/shell.qml");
        let mut lock = Vec::new();
        for field in ["id", config.to_str().unwrap(), "shell", "app"] {
            put_string(&mut lock, field);
        }
        lock.extend([0; 13]);
        lock.extend(42u32.to_be_bytes());
        put_string(&mut lock, "wayland/test");
        assert_eq!(matches_instance(&lock, config, 42, "wayland/test"), Some(true));
        assert_eq!(matches_instance(&lock, config, 42, "wayland/other"), Some(false));
        assert_eq!(matches_instance(&lock, Path::new("/other"), 42, "wayland/test"), Some(false));
        assert_eq!(matches_instance(&lock, config, 41, "wayland/test"), None);
        lock.pop();
        assert_eq!(matches_instance(&lock, config, 42, "wayland/test"), None);
    }

    fn toggle_definition() -> Vec<u8> {
        let mut buf = Vec::new();
        for s in ["toggle", "void"] {
            put_string(&mut buf, s);
        }
        buf.extend(1u32.to_be_bytes());
        put_string(&mut buf, "name");
        put_string(&mut buf, "string");
        buf
    }

    #[test]
    fn target_list_falls_back_for_unknown_layouts() {
        let mut reply = vec![TARGET_LIST, 0, 0, 0, 1];
        put_string(&mut reply, "drawers");
        reply.extend(1u32.to_be_bytes());
        reply.extend(toggle_definition());
        reply.extend([0; 8]);
        assert_eq!(format_targets(&reply).as_deref(), Some("target drawers\n  function toggle(name: string): void"));
        *reply.last_mut().unwrap() = 1;
        assert_eq!(format_targets(&reply), None);
    }

    #[test]
    fn lost_reply_after_toggle_is_an_error_not_a_fallback() {
        let path = PathBuf::from(format!("target/test-ipc-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let mut query = request(QUERY, "drawers", "toggle");
            let (mut stream, _) = listener.accept().unwrap();
            let mut actual = vec![0; query.len()];
            stream.read_exact(&mut actual).unwrap();
            assert_eq!(actual, query);
            stream.write_all(&[FUNCTION]).unwrap();
            stream.write_all(&toggle_definition()).unwrap();
            drop(stream);

            query[0] = CALL;
            query.extend(1u32.to_be_bytes());
            put_string(&mut query, "launcher");
            let (mut stream, _) = listener.accept().unwrap();
            actual.resize(query.len(), 0);
            stream.read_exact(&mut actual).unwrap();
            assert_eq!(actual, query);
            // Drop the connection after receiving the full command.
        });
        let result = call_at(&path, "drawers", "toggle", &["launcher".into()]);
        fs::remove_file(path).unwrap();
        assert!(matches!(result, Some(Err(_))));
        server.join().unwrap();
    }
}
