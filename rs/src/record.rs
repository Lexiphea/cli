//! `caelestia record`: start, pause or stop a gpu-screen-recorder recording.

use crate::scheme::{Stop, fail};
use crate::theme::Config;
use crate::util::{
    Paths, atomic_write_open, hypr_json, kill_pid, local_timestamp, new_session, notify, pid_alive, pids_by_name,
};
use serde_json::Value;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const RECORDER: &str = "gpu-screen-recorder";
/// Recording at a high refresh rate (e.g. 280 Hz) makes huge files for no visible gain
const MAX_FPS: i64 = 60;

pub struct Args {
    /// `-r` alone means "pick one with slurp"
    pub region: Option<Option<String>>,
    /// A Hyprland window address, recorded through the screencast portal so it needn't be on screen
    pub window: Option<String>,
    /// A workspace name, recorded the same way
    pub workspace: Option<String>,
    pub sound: bool,
    pub pause: bool,
    pub clipboard: bool,
}

pub fn run(p: &Paths, a: &Args) -> Result<(), Stop> {
    const SIGUSR2: i32 = 12;
    let state = p.c_state.join("record");
    if a.pause {
        for pid in pids_by_name(RECORDER) {
            kill_pid(pid, SIGUSR2);
        }
        Ok(())
    } else {
        let pids = pids_by_name(RECORDER);
        if !pids.is_empty() { stop(p, a, &state, &pids).map_err(|e| fail(e.to_string())) } else { start(p, a, &state) }
    }
}

/// `WxH+X+Y`, as slurp prints it.
fn parse_region(r: &str) -> Option<[i64; 4]> {
    let (w, rest) = r.split_once('x')?;
    let (h, rest) = rest.split_once('+')?;
    let (x, y) = rest.split_once('+')?;
    let y = y.split(|c: char| !c.is_ascii_digit() && c != '-').next()?;
    Some([x.parse().ok()?, y.parse().ok()?, w.parse().ok()?, h.parse().ok()?])
}

fn refresh(m: &Value) -> i64 {
    m["refreshRate"].as_f64().unwrap_or(0.0).round_ties_even() as i64
}

fn start(p: &Paths, a: &Args, state: &Path) -> Result<(), Stop> {
    let mut args: Vec<String> = vec!["-w".into()];
    let monitors = hypr_json("monitors").map_err(|e| fail(format!("cannot query Hyprland monitors: {e}")))?;
    let monitors = monitors.as_array().map(Vec::as_slice).unwrap_or_default();
    let int = |m: &Value, k: &str| m[k].as_i64().unwrap_or(0);
    let io_fail = |e: io::Error| fail(e.to_string());
    fs::create_dir_all(state).map_err(io_fail)?;
    // hypr/xdph-picker answers the portal's picker with this target instead of showing a popup
    let target = match (&a.window, &a.workspace) {
        (Some(w), _) => Some(format!("window:{w}")),
        (None, Some(w)) => Some(format!("workspace:{w}")),
        (None, None) => None,
    };
    if target.is_none()
        && let Some(region) = &a.region
    {
        let region = match region {
            Some(r) => r.trim().to_owned(),
            None => {
                let o = Command::new("slurp")
                    .args(["-f", "%wx%h+%x+%y"])
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|e| fail(format!("cannot run slurp: {e}")))?;
                if !o.status.success() {
                    return Err(fail("no region selected"));
                }
                String::from_utf8_lossy(&o.stdout).trim().to_owned()
            }
        };
        let [x, y, w, h] = parse_region(&region).ok_or_else(|| fail(format!("invalid region: {region}")))?;
        // The highest refresh rate of the monitors the region touches
        let fps = monitors
            .iter()
            .filter(|m| {
                let [mx, my, mw, mh] = [int(m, "x"), int(m, "y"), int(m, "width"), int(m, "height")];
                mx < x + w && mx + mw > x && my < y + h && my + mh > y
            })
            .map(refresh)
            .max()
            .unwrap_or(0);
        args.extend(["region".into(), "-region".into(), region, "-f".into(), fps.min(MAX_FPS).to_string()]);
    } else {
        let m = monitors.iter().find(|m| m["focused"] == true).ok_or_else(|| fail("no focused monitor"))?;
        let name = if target.is_some() { "portal" } else { m["name"].as_str().unwrap_or_default() };
        args.extend([name.to_owned(), "-f".into(), refresh(m).min(MAX_FPS).to_string()]);
    }
    if a.sound {
        args.extend(["-a".into(), "default_output".into()]);
    }
    match Config::load(p)?.section("record")?.get("extraArgs") {
        None => {}
        Some(Value::Array(extra)) if extra.iter().all(Value::is_string) => {
            args.extend(extra.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        Some(_) => return Err(fail("cli.json: record.extraArgs must be a list of strings")),
    }

    let recording = state.join("recording.mp4");
    args.extend(["-o".into(), recording.to_string_lossy().into_owned()]);
    start_supervised(state, &args, target.as_deref()).map_err(io_fail)
}

/// The recorder's parent must stay around to inspect its exit status. Let a
/// short-lived supervisor do that, but report launch errors to the caller.
fn start_supervised(state: &Path, args: &[String], target: Option<&str>) -> io::Result<()> {
    let launch = |ready: &mut Option<io::PipeWriter>| launch(state, args, target, ready);
    let Ok((mut rx, tx)) = io::pipe() else { return launch(&mut None) };
    // SAFETY: the record command is single-threaded. The supervisor is forked
    // before spawning the recorder so it can still wait for the recorder.
    match unsafe { libc::fork() } {
        -1 => launch(&mut None),
        0 => {
            drop(rx);
            let mut ready = Some(tx);
            let result = detach().and_then(|()| launch(&mut ready));
            if let (Err(e), Some(mut tx)) = (result, ready) {
                let _ = write!(tx, "{e}");
            }
            Ok(())
        }
        _ => {
            drop(tx);
            let mut reply = String::new();
            rx.read_to_string(&mut reply)?;
            match reply.as_str() {
                "started" => Ok(()),
                "" => Err(io::Error::other("recorder supervisor exited before startup")),
                _ => Err(io::Error::other(reply)),
            }
        }
    }
}

fn detach() -> io::Result<()> {
    // Don't keep the invoking shell's pipes open after acknowledging startup.
    // Preserve diagnostics sent to a terminal or an explicit log file.
    let null = fs::File::options().read(true).write(true).open("/dev/null")?;
    // SAFETY: this is the newly forked supervisor, with no other threads.
    if unsafe { libc::setsid() } < 0 {
        return Err(io::Error::last_os_error());
    }
    for fd in 0..=2 {
        if fd == 0
            || fs::metadata(format!("/proc/self/fd/{fd}"))
                .is_ok_and(|m| m.file_type().is_fifo() || m.file_type().is_socket())
        {
            // SAFETY: null is open and fd is one of the three standard streams.
            if unsafe { libc::dup2(null.as_raw_fd(), fd) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

fn acknowledge(ready: &mut Option<io::PipeWriter>) {
    if let Some(mut tx) = ready.take() {
        let _ = tx.write_all(b"started");
    }
}

fn launch(state: &Path, args: &[String], target: Option<&str>, ready: &mut Option<io::PipeWriter>) -> io::Result<()> {
    let request = target.map(|target| PortalRequest::publish(state, target)).transpose()?;
    let mut child = new_session(Command::new(RECORDER).args(args))
        .spawn()
        .map_err(|e| io::Error::other(format!("cannot run {RECORDER}: {e}")))?;

    let id = notify(&["-p".into(), "Recording started".into(), "Recording...".into()])?;
    fs::write(state.join("notifid.txt"), &id)?;
    // Keep the one-second startup failure check, sleeping until the child exits
    // or the deadline passes. Fall back to periodic checks without pidfds.
    let end = Instant::now() + Duration::from_secs(1);
    let child_fd = pidfd(child.id() as i32);
    while Instant::now() < end {
        // xdph-picker unlinks the request as soon as it has read the target.
        // Keep watching the recorder after the caller is free to return.
        if ready.is_some() && !request.as_ref().is_some_and(PortalRequest::pending) {
            acknowledge(ready);
        }
        match child.try_wait()? {
            Some(s) if !s.success() => {
                close_notification(&id);
                let code = s.code().map_or_else(|| s.to_string(), |c| c.to_string());
                let msg = format!(
                    "An error occurred attempting to start recorder. Command `{RECORDER} {}` failed with exit code {code}",
                    args.join(" ")
                );
                notify(&["Recording failed".into(), msg])?;
                break;
            }
            Some(_) => break,
            None => {
                let mut remaining = end.saturating_duration_since(Instant::now());
                if ready.is_some() {
                    remaining = remaining.min(Duration::from_millis(5));
                }
                if !child_fd.as_ref().is_some_and(|fd| wait_pidfd(fd, remaining.as_millis() as i32 + 1)) {
                    sleep(remaining.min(Duration::from_millis(20)));
                }
            }
        }
    }
    // For a slow picker or early recorder exit, clean up before returning.
    drop(request);
    acknowledge(ready);
    Ok(())
}

struct PortalRequest {
    path: PathBuf,
    file: fs::File,
}

impl PortalRequest {
    fn publish(state: &Path, target: &str) -> io::Result<Self> {
        let path = state.join("portal-target");
        let file = atomic_write_open(&path, target)?;
        Ok(Self { path, file })
    }

    fn pending(&self) -> bool {
        // A new recording can publish another target before our supervisor
        // exits. Track the original inode, not the existence of the path.
        let Ok(original) = self.file.metadata() else { return false };
        original.nlink() != 0
            && fs::symlink_metadata(&self.path).is_ok_and(|m| (m.dev(), m.ino()) == (original.dev(), original.ino()))
    }
}

impl Drop for PortalRequest {
    fn drop(&mut self) {
        if self.pending() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[test]
fn old_supervisor_leaves_new_portal_request_alone() {
    let dir = PathBuf::from(format!("target/test-portal-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let first = PortalRequest::publish(&dir, "window:0x2a").unwrap();
    assert!(first.pending());
    fs::remove_file(&first.path).unwrap();
    let next = PortalRequest::publish(&dir, "workspace:demo").unwrap();
    assert!(!first.pending());
    drop(first);
    assert_eq!(fs::read_to_string(&next.path).unwrap(), "workspace:demo");
    drop(next);
    fs::remove_dir(dir).unwrap();
}

fn close_notification(id: &str) {
    let _ = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest=org.freedesktop.Notifications",
            "--object-path=/org/freedesktop/Notifications",
            "--method=org.freedesktop.Notifications.CloseNotification",
            id,
        ])
        .stdout(Stdio::null())
        .status();
}

fn recordings_dir(p: &Paths) -> PathBuf {
    let var = |k: &str| env::var_os(k).map(PathBuf::from);
    var("CAELESTIA_RECORDINGS_DIR")
        .unwrap_or_else(|| var("XDG_VIDEOS_DIR").unwrap_or_else(|| p.home.join("Videos")).join("Recordings"))
}

/// `Path.as_uri()`: percent-encode everything but unreserved characters and `/`.
fn file_uri(p: &Path) -> String {
    let mut s = String::from("file://");
    for b in p.as_os_str().as_encoded_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' | b'/' => s.push(*b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

fn pidfd(pid: i32) -> Option<OwnedFd> {
    // SAFETY: pidfd_open takes a PID and flags, and returns a new owned descriptor on success.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

/// True when poll completed (including a timeout), false to use the portable fallback.
fn wait_pidfd(fd: &OwnedFd, timeout_ms: i32) -> bool {
    let mut event = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: event is a writable one-element array. fd stays open during the call.
    let result = unsafe { libc::poll(&mut event, 1, timeout_ms) };
    result == 0 || (result > 0 && event.revents & (libc::POLLIN | libc::POLLHUP) != 0)
}

fn stop(p: &Paths, a: &Args, state: &Path, pids: &[i32]) -> io::Result<()> {
    let handles: Vec<_> = pids.iter().copied().map(pidfd).collect();
    for &pid in pids {
        kill_pid(pid, libc::SIGTERM);
    }
    // Wait for every recorder to finish writing before moving the file.
    for (&pid, fd) in pids.iter().zip(handles) {
        if !fd.is_some_and(|fd| wait_pidfd(&fd, -1)) {
            while pid_alive(pid) {
                sleep(Duration::from_millis(15));
            }
        }
    }

    let dir = recordings_dir(p);
    fs::create_dir_all(&dir)?;
    let path = recording_path(&dir, &local_timestamp()?)?;
    let recording = state.join("recording.mp4");
    if let Err(e) = fs::rename(&recording, &path) {
        if e.kind() != io::ErrorKind::CrossesDevices {
            return Err(e);
        }
        fs::copy(&recording, &path)?;
        fs::remove_file(&recording)?;
    }

    if let Ok(id) = fs::read_to_string(state.join("notifid.txt")) {
        close_notification(&id);
    }

    if a.clipboard {
        let mut c = Command::new("wl-copy").args(["--type", "text/uri-list"]).stdin(Stdio::piped()).spawn()?;
        let uri = file_uri(&fs::canonicalize(&path)?);
        c.stdin.take().expect("piped").write_all(format!("{uri}\n").as_bytes())?;
        c.wait()?;
    }

    saved_notification(&path)
}

// Short recordings can now finish in the same second.
fn recording_path(dir: &Path, stamp: &str) -> io::Result<PathBuf> {
    let mut path = dir.join(format!("recording_{stamp}.mp4"));
    let mut index = 1;
    while path.try_exists()? {
        path = dir.join(format!("recording_{stamp}_{index}.mp4"));
        index += 1;
    }
    Ok(path)
}

#[test]
fn successive_stops_keep_previous_files() {
    let dir = PathBuf::from(format!("target/test-recording-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for name in ["recording_time.mp4", "recording_time_1.mp4", "recording_time_2.mp4"] {
        let path = recording_path(&dir, "time").unwrap();
        assert_eq!(path, dir.join(name));
        fs::File::create_new(path).unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
}

/// Wait for notification delivery, then let the caller start another recording
/// while the user decides what to do with this one.
fn saved_notification(path: &Path) -> io::Result<()> {
    let identity = || fs::symlink_metadata(path).map(|m| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()));
    let saved = identity()?;
    let mut notification = new_session(
        Command::new("notify-send")
            .args(["-a", "caelestia-cli", "-p", "--action=watch=Watch", "--action=open=Open", "--action=delete=Delete"])
            .arg("Recording stopped")
            .arg(format!("Recording saved in {}", path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .spawn()?;
    // With -p and --action, notify-send prints the notification ID first and
    // the selected action later. Keep the same reader in case both arrive together.
    let mut lines = BufReader::new(notification.stdout.take().expect("piped")).lines();
    let id = lines.next().transpose()?;
    if id.and_then(|s| s.parse::<u32>().ok()).is_none() {
        return Err(io::Error::other(format!("notify-send returned no notification ID ({})", notification.wait()?)));
    }
    // SAFETY: the record command is single-threaded. Keep the working directory
    // for relative recording paths and disconnect standard streams from the caller.
    // The child inherits the action pipe. If fork fails, handle it in the foreground.
    let foreground = unsafe { libc::daemon(1, 0) } != 0;
    let action = lines.next().transpose()?;
    if foreground {
        notification.wait()?;
    }
    let Some(action) = action else { return Ok(()) };
    // A delayed action must not target a replacement at the same timestamped path.
    if identity().ok() != Some(saved) {
        return Ok(());
    }
    let open = |target: &Path| new_session(Command::new("xdg-open").arg(target)).spawn().map(drop);
    match action.as_str() {
        "watch" => open(path)?,
        "open" => {
            let shown = Command::new("dbus-send")
                .args([
                    "--session",
                    "--dest=org.freedesktop.FileManager1",
                    "--type=method_call",
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1.ShowItems",
                    &format!("array:string:{}", file_uri(&fs::canonicalize(path)?)),
                    "string:",
                ])
                .status()?;
            if !shown.success() {
                open(path.parent().unwrap_or(Path::new(".")))?;
            }
        }
        "delete" => fs::remove_file(path)?,
        _ => {}
    }
    Ok(())
}
