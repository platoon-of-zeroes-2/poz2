//! Milestone 54: friend-friendly startup.
//!
//! - `poz2.log` in the POZ2 data folder: every startup line, the GPU adapter and
//!   every Bevy / wgpu warning, so a Windows release build (no console) still leaves a
//!   trail.
//! - A native fatal-error popup (Windows `MessageBoxW`, Linux `zenity` / `kdialog`) when
//!   nobody is watching a terminal.
//! - `server.json` beside the executable: pre-fills the dedicated-server address and can
//!   open the main menu on a double-click.
//! - The system clipboard (`arboard`: Win32, X11 and Wayland, no helper program), and a
//!   native folder picker for the "Locate Company of Heroes 2" screen (PowerShell on
//!   Windows, `zenity` / `kdialog` on Linux).

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use bevy::log::BoxedLayer;
use bevy::log::tracing_subscriber::{self, Layer};
use serde::Deserialize;

/// Name of the startup log in the data folder.
pub const APP_LOG_NAME: &str = "poz2.log";
/// Environment override for the startup log (tests and portable installs).
pub const APP_LOG_PATH_ENV: &str = "POZ2_LOG_PATH";
/// Optional friend config beside the executable.
pub const SERVER_JSON_NAME: &str = "server.json";
/// Port `poz2-server` listens on by default.
pub const DEFAULT_SERVER_PORT: u16 = 7777;

static APP_LOG: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();
static APP_LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Open (truncate) `poz2.log` and write a header. Returns its path, or `None` when
/// no data folder is known or it cannot be written (logging then goes to stdout only).
pub fn init_app_log() -> Option<PathBuf> {
    let path = std::env::var_os(APP_LOG_PATH_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| poz2_vfs::poz2_data_file(APP_LOG_NAME))?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::File::create(&path).ok()?;
    let _ = APP_LOG.set(Mutex::new(Some(file)));
    let _ = APP_LOG_PATH.set(path.clone());
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Milestone 65: `POZ2 v0.65.0 (abc1234) (linux x86_64, release build) ...`.
    log_line(&format!(
        "POZ2 {} ({} {}, {} build) started at unix time {secs}",
        poz2_version::build_version_label(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        if cfg!(debug_assertions) { "debug" } else { "release" },
    ));
    if let Ok(exe) = std::env::current_exe() {
        log_line(&format!("executable: {}", exe.display()));
    }
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    log_line(&format!("arguments: {args:?}"));
    if let Some(dir) = poz2_vfs::poz2_data_dir() {
        log_line(&format!("data folder: {}", dir.display()));
    }
    Some(path)
}

/// Where [`init_app_log`] writes, once it ran.
pub fn app_log_path() -> Option<&'static Path> {
    APP_LOG_PATH.get().map(PathBuf::as_path)
}

/// Append one line to `poz2.log` (no-op before [`init_app_log`]).
pub fn log_line(line: &str) {
    if let Some(lock) = APP_LOG.get()
        && let Ok(mut guard) = lock.lock()
            && let Some(file) = guard.as_mut() {
                let _ = writeln!(file, "{line}");
                let _ = file.flush();
            }
}

/// `std::io::Write` into `poz2.log`, for the Bevy log layer.
pub struct AppLogWriter;

impl Write for AppLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(lock) = APP_LOG.get()
            && let Ok(mut guard) = lock.lock()
                && let Some(file) = guard.as_mut() {
                    file.write_all(buf)?;
                }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(lock) = APP_LOG.get()
            && let Ok(mut guard) = lock.lock()
                && let Some(file) = guard.as_mut() {
                    file.flush()?;
                }
        Ok(())
    }
}

/// `LogPlugin::custom_layer`: Bevy and wgpu `INFO`+ events (adapter, backend, shader and
/// surface errors) also go to `poz2.log`.
pub fn bevy_log_layer(_app: &mut bevy::app::App) -> Option<BoxedLayer> {
    let mut layers: Vec<BoxedLayer> = Vec::new();
    if APP_LOG.get().is_some() {
        layers.push(Box::new(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_target(true)
                .with_writer(|| AppLogWriter)
                .with_filter(tracing_subscriber::filter::LevelFilter::INFO),
        ));
    }
    // M83: per-system timing for `--fps-bench` (cargo feature `trace`).
    #[cfg(feature = "trace")]
    layers.push(Box::new(crate::perf_trace::SystemTimingLayer));
    if layers.is_empty() {
        return None;
    }
    Some(Box::new(layers))
}

/// Print a line to stdout and append it to `poz2.log`.
macro_rules! slog {
    ($($t:tt)*) => {{
        let line = format!($($t)*);
        println!("{line}");
        $crate::startup::log_line(&line);
    }};
}

/// Print a warning to stderr and append it to `poz2.log`.
macro_rules! swarn {
    ($($t:tt)*) => {{
        let line = format!($($t)*);
        eprintln!("{line}");
        $crate::startup::log_line(&line);
    }};
}

/// True when a person can read stderr (started from a terminal).
pub fn has_terminal() -> bool {
    std::io::stderr().is_terminal()
}

/// Report a fatal startup error: stderr, `poz2.log`, and a native popup when no
/// terminal is attached (always on Windows release builds, which have no console).
pub fn report_fatal_error(title: &str, message: &str) {
    eprintln!("{title}: {message}");
    log_line(&format!("FATAL: {title}: {message}"));
    let mut full = message.to_string();
    if let Some(log) = app_log_path() {
        full.push_str(&format!("\n\nDetails were written to:\n{}", log.display()));
    }
    if !has_terminal() || cfg!(all(windows, not(debug_assertions))) {
        show_error_popup(title, &full);
    }
}

#[cfg(windows)]
fn show_error_popup(title: &str, message: &str) {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(hwnd: *mut core::ffi::c_void, text: *const u16, caption: *const u16, utype: u32) -> i32;
    }
    let wide = |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect() };
    let (text, caption) = (wide(message), wide(title));
    const MB_OK: u32 = 0x0;
    const MB_ICONERROR: u32 = 0x10;
    const MB_SETFOREGROUND: u32 = 0x10000;
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the call; a
    // null owner window is allowed.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    }
}

#[cfg(not(windows))]
fn show_error_popup(title: &str, message: &str) {
    let tries: [(&str, Vec<String>); 3] = [
        ("zenity", vec!["--error".into(), format!("--title={title}"), "--no-markup".into(), format!("--text={message}")]),
        ("kdialog", vec!["--title".into(), title.into(), "--error".into(), message.into()]),
        ("notify-send", vec!["--urgency=critical".into(), title.into(), message.into()]),
    ];
    for (cmd, args) in tries {
        if std::process::Command::new(cmd)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok()
        {
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// server.json
// ---------------------------------------------------------------------------

/// `server.json` placed beside the executable by whoever shared the build, e.g.
/// `{ "server": "my-host.example:7777", "open_menu": true }`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FriendServerConfig {
    /// Dedicated `poz2-server` address (`host:port`, or `host` for port 7777).
    #[serde(default)]
    pub server: Option<String>,
    /// Open the main menu instead of a quick skirmish when started without `--menu`.
    #[serde(default)]
    pub open_menu: Option<bool>,
    /// Optional community server directory for *Browse Matches*: an `https://` URL or a
    /// local JSON file (`poz2.directory.v1`). Unset by default.
    #[serde(default)]
    pub directory: Option<String>,
}

impl FriendServerConfig {
    /// The normalised server address, when one is set.
    pub fn server_addr(&self) -> Option<String> {
        self.server.as_deref().and_then(normalize_server_addr)
    }
}

/// Parse `server.json` text (comments are not JSON; keys starting with `_` are ignored).
pub fn parse_server_json(text: &str) -> Result<FriendServerConfig, String> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|err| err.to_string())
}

/// `server.json` beside the executable: `None` when absent, else its path and
/// contents (or the parse error).
pub fn load_server_json(dir: &Path) -> Option<(PathBuf, Result<FriendServerConfig, String>)> {
    let path = dir.join(SERVER_JSON_NAME);
    let text = std::fs::read_to_string(&path).ok()?;
    Some((path, parse_server_json(&text)))
}

/// `host:port` with the default port added when it is missing. `None` for blank text
/// or text with spaces.
pub fn normalize_server_addr(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let t = t.strip_prefix("tcp://").unwrap_or(t);
    let has_port = if let Some(rest) = t.strip_prefix('[') {
        // `[ipv6]:port`
        rest.split_once(']').is_some_and(|(_, tail)| tail.starts_with(':'))
    } else {
        t.matches(':').count() == 1
    };
    Some(if has_port {
        t.to_string()
    } else if t.contains(':') {
        format!("[{t}]:{DEFAULT_SERVER_PORT}")
    } else {
        format!("{t}:{DEFAULT_SERVER_PORT}")
    })
}

/// Where the lobby's server address came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerAddrSource {
    CommandLine,
    SavedProfile,
    ServerJson,
    /// The public server an official build was made for ([`poz2_net::default_server_addr`]).
    Build,
}

/// The lobby's pre-filled server address: an explicit `--server` wins, then the address
/// the player saved by connecting elsewhere, then `server.json`, then the server this build
/// was made for. `None` keeps the built-in default.
pub fn choose_server_addr(
    cli: Option<&str>,
    saved: Option<&str>,
    server_json: Option<&str>,
    build: Option<&str>,
) -> Option<(String, ServerAddrSource)> {
    [
        (cli, ServerAddrSource::CommandLine),
        (saved, ServerAddrSource::SavedProfile),
        (server_json, ServerAddrSource::ServerJson),
        (build, ServerAddrSource::Build),
    ]
    .into_iter()
    .find_map(|(addr, source)| addr.and_then(normalize_server_addr).map(|a| (a, source)))
}

/// Open the main menu instead of the command-line quick skirmish when: `--menu` was
/// passed; or `server.json` says `"open_menu": true`; or the program was started with
/// no arguments and no terminal (a double-click), unless `server.json` says
/// `"open_menu": false`. JD's `poz2-client` from a terminal keeps its default.
pub fn should_open_menu(
    cli_menu: bool,
    server_json_open_menu: Option<bool>,
    started_without_args: bool,
    from_terminal: bool,
) -> bool {
    cli_menu
        || match server_json_open_menu {
            Some(open) => open,
            None => started_without_args && !from_terminal,
        }
}

// ---------------------------------------------------------------------------
// Clipboard, folder picker, relaunch
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn hidden_command(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(windows))]
fn hidden_command(program: &str) -> std::process::Command {
    std::process::Command::new(program)
}

fn first_output(candidates: &[(&str, &[&str])]) -> Option<String> {
    for (program, args) in candidates {
        let Ok(out) = hidden_command(program)
            .args(*args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// Do `job` with the system clipboard. `None` without one: a headless machine, or a display
/// server that refuses.
///
/// On Linux whoever copied keeps serving the text to those who paste it, so the clipboard stays
/// open until the game ends.
fn with_clipboard<T>(job: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Option<T> {
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let mut held = CLIPBOARD.lock().unwrap_or_else(|poison| poison.into_inner());
    if held.is_none() {
        match arboard::Clipboard::new() {
            Ok(clipboard) => *held = Some(clipboard),
            Err(err) => {
                log_line(&format!("clipboard: not available: {err}"));
                return None;
            }
        }
    }
    match job(held.as_mut()?) {
        Ok(done) => Some(done),
        // Nothing was copied yet, or it is a picture: no fault of the clipboard.
        Err(arboard::Error::ContentNotAvailable) => None,
        Err(err) => {
            log_line(&format!("clipboard: {err}"));
            // The display server may have restarted: connect again next time.
            *held = None;
            None
        }
    }
}

/// The first line with anything on it.
fn first_line(text: &str) -> Option<String> {
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

/// The clipboard's text (first line), if there is any. Unit tests leave the clipboard of whoever
/// runs them alone.
pub fn read_clipboard() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    first_line(&with_clipboard(|c| c.get_text())?)
}

/// Put `text` on the clipboard. `false` when there is none to put it on.
pub fn write_clipboard(text: &str) -> bool {
    !cfg!(test) && with_clipboard(|c| c.set_text(text)).is_some()
}

/// Ask the OS for a folder (blocks until the dialog closes). `None` when cancelled or
/// no picker is available.
pub fn browse_for_folder(title: &str) -> Option<PathBuf> {
    let picked = if cfg!(windows) {
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '{}'; $d.ShowNewFolderButton = $false; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $d.SelectedPath }}",
            title.replace('\'', "''")
        );
        first_output(&[("powershell", &["-NoProfile", "-NonInteractive", "-STA", "-Command", &script])])
    } else {
        let zenity_title = format!("--title={title}");
        let home = poz2_vfs::paths::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
        first_output(&[
            ("zenity", &["--file-selection", "--directory", &zenity_title]),
            ("kdialog", &["--title", title, "--getexistingdirectory", &home]),
        ])
    }?;
    Some(PathBuf::from(picked))
}

/// Arguments for a relaunch: the current ones with any `--coh2-dir` replaced by `dir`.
pub fn relaunch_args(current: &[std::ffi::OsString], dir: &Path) -> Vec<std::ffi::OsString> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for arg in current {
        if skip_next {
            skip_next = false;
            continue;
        }
        let s = arg.to_string_lossy();
        if s == "--coh2-dir" {
            skip_next = true;
            continue;
        }
        if s.starts_with("--coh2-dir=") {
            continue;
        }
        out.push(arg.clone());
    }
    out.push("--coh2-dir".into());
    out.push(dir.as_os_str().to_owned());
    out
}

/// Start a fresh copy of this program pointed at `dir` (a Bevy window cannot be
/// reopened in the same process after the setup screen closes).
pub fn relaunch_with_coh2_dir(dir: &Path) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let current: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    std::process::Command::new(exe).args(relaunch_args(&current, dir)).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PT-39: opening the clipboard on a machine without a display is an answer, not a crash. (It
    /// is only looked at: its text belongs to whoever runs the tests.)
    #[test]
    fn a_missing_clipboard_is_no_crash_and_a_paste_is_its_first_line() {
        let opened = with_clipboard(|_| Ok(()));
        assert_eq!(opened.is_some(), with_clipboard(|_| Ok(())).is_some());
        assert_eq!(with_clipboard(|_| Err::<(), _>(arboard::Error::ContentNotAvailable)), None);
        assert_eq!(first_line("\r\n  K7M-2QX \r\nsee you"), Some("K7M-2QX".to_string()));
        assert_eq!(first_line(" \n"), None);
    }

    #[test]
    fn server_json_parses_and_normalises_its_address() {
        let cfg = parse_server_json(r#"{ "server": "friends.example.net:7777", "open_menu": true }"#).unwrap();
        assert_eq!(cfg.server_addr().as_deref(), Some("friends.example.net:7777"));
        assert_eq!(cfg.open_menu, Some(true));
        // A byte-order mark (Windows Notepad), a missing port and unknown keys are fine.
        let cfg = parse_server_json("\u{feff}{ \"server\": \"10.0.0.5\", \"_comment\": \"hi\" }").unwrap();
        assert_eq!(cfg.server_addr().as_deref(), Some("10.0.0.5:7777"));
        assert_eq!(cfg.open_menu, None);
        assert_eq!(parse_server_json("{}").unwrap(), FriendServerConfig::default());
        assert!(parse_server_json("{ server: nope }").is_err());
    }

    #[test]
    fn the_shipped_example_server_json_parses_and_names_no_real_host() {
        let text = include_str!("../../../server.example.json");
        let cfg = parse_server_json(text).expect("server.example.json parses");
        let addr = cfg.server_addr().expect("example has an address");
        assert!(addr.ends_with(":7777"), "{addr}");
        let host = addr.rsplit_once(':').unwrap().0;
        assert!(
            host.ends_with(".example") || host.ends_with(".example.com") || host.ends_with(".example.net") || host.ends_with(".invalid"),
            "the example must use a reserved example host, never a real address: {host}"
        );
        assert_eq!(cfg.open_menu, Some(true));
    }

    #[test]
    fn server_addresses_normalise() {
        assert_eq!(normalize_server_addr(" host:7000 ").as_deref(), Some("host:7000"));
        assert_eq!(normalize_server_addr("host").as_deref(), Some("host:7777"));
        assert_eq!(normalize_server_addr("tcp://host:1").as_deref(), Some("host:1"));
        assert_eq!(normalize_server_addr("[::1]:7000").as_deref(), Some("[::1]:7000"));
        assert_eq!(normalize_server_addr("::1").as_deref(), Some("[::1]:7777"));
        assert_eq!(normalize_server_addr(""), None);
        assert_eq!(normalize_server_addr("two words"), None);
    }

    #[test]
    fn server_address_priority_is_cli_then_saved_then_server_json_then_build() {
        use ServerAddrSource::*;
        assert_eq!(choose_server_addr(Some("a:1"), Some("b:2"), Some("c:3"), Some("d:4")), Some(("a:1".into(), CommandLine)));
        assert_eq!(choose_server_addr(None, Some("b:2"), Some("c:3"), Some("d:4")), Some(("b:2".into(), SavedProfile)));
        assert_eq!(choose_server_addr(None, None, Some("c"), Some("d:4")), Some(("c:7777".into(), ServerJson)));
        assert_eq!(choose_server_addr(None, Some("  "), Some("c:3"), None), Some(("c:3".into(), ServerJson)));
        assert_eq!(choose_server_addr(None, None, None, Some("d")), Some(("d:7777".into(), Build)));
        assert_eq!(choose_server_addr(None, None, None, None), None);
    }

    #[test]
    fn double_click_opens_the_menu_but_the_terminal_default_is_kept() {
        // JD from a terminal, no flags: the quick skirmish as before.
        assert!(!should_open_menu(false, None, true, true));
        // A double-click (no args, no terminal): the main menu.
        assert!(should_open_menu(false, None, true, false));
        // A script with arguments but no terminal keeps the old default.
        assert!(!should_open_menu(false, None, false, false));
        // server.json decides when it says so; --menu always wins.
        assert!(should_open_menu(false, Some(true), false, true));
        assert!(!should_open_menu(false, Some(false), true, false));
        assert!(should_open_menu(true, Some(false), false, true));
    }

    #[test]
    fn relaunch_replaces_any_coh2_dir_argument() {
        let os = |v: &[&str]| v.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        let dir = Path::new("/games/Company of Heroes 2");
        assert_eq!(
            relaunch_args(&os(&["--menu", "--coh2-dir", "/old", "--coh2-dir=/older", "--seed", "4"]), dir),
            os(&["--menu", "--seed", "4", "--coh2-dir", "/games/Company of Heroes 2"])
        );
        assert_eq!(relaunch_args(&[], dir), os(&["--coh2-dir", "/games/Company of Heroes 2"]));
    }

    #[test]
    fn log_lines_before_init_are_harmless() {
        // No log file in unit tests: writing must not panic.
        log_line("test line");
        let mut w = AppLogWriter;
        assert_eq!(w.write(b"abc").unwrap(), 3);
        w.flush().unwrap();
    }
}
