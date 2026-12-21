use std::ffi::CString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use anyhow::{Result, anyhow, bail};

use crate::manifest::{Manifest, ReleaseInfo};
use crate::repo::Package;
use crate::titanfall;

// the Steam Frame runs Steam's Titanfall 2 in its Proton prefix through the mod's frame/ launcher scripts
pub const HAS_BIG_WALK: bool = false;
// Steam keeps the plain name
pub const APP_TITLE: &str = "CircuitLord's VR Mod Installer (Steam Frame Edition)";
pub const TITANFALL2_TITLE: &str = "Titanfall 2 VR: Standalone";
pub const IN_DASHBOARD: bool = true;
// play_vr.sh starts the EA app and waits for its sign in
pub const EA_SIGN_IN_STEP: bool = false;
pub const ASSET_PATCHER_NAME: &str = "asset_patcher";
// the package's frame/ folder is the Steam Frame launcher
pub const INSTALLS_FRAME_LAUNCHER: bool = true;
pub const TITANFALL2_LAUNCH_HINT: &str = "If the EA app opens, make sure you're signed in.";

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap())
}

fn xdg(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable).filter(|value| !value.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(fallback))
}

pub fn local_app_data() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn app_data() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

pub fn os_version() -> String {
    let release = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    format!("Unix {}", release.trim())
}

// gaming mode has no desktop browser, so web pages open in Steam's browser, which shows in the headset
pub fn open_url(url: &str) -> Result<()> {
    open_target(&format!("steam://openurl/{url}"))
}

fn open_target(target: &str) -> Result<()> {
    Command::new("xdg-open").arg(target).spawn()?;
    Ok(())
}

pub fn open_file(path: &Path) -> Result<()> {
    open_target(&path.to_string_lossy())
}

pub fn open_folder(path: &Path) -> Result<()> {
    if !path.is_dir() {
        bail!("folder not found: {}", path.display());
    }
    open_file(path)
}

// file managers share no select argument, so the containing folder opens
pub fn reveal_file(path: &Path) -> Result<()> {
    open_folder(path.parent().unwrap())
}

pub fn crash_report_directory() -> PathBuf {
    let desktop = home().join("Desktop");
    fs::create_dir_all(&desktop).unwrap();
    desktop
}

// proton has no windows event log
pub fn crash_events(_exe_name: &str) -> Option<String> {
    None
}

pub fn gpu_reset_events() -> Option<String> {
    None
}

// forwards to the running client
pub fn steam_exe_path() -> Option<String> {
    Some("steam".into())
}

pub fn steam_root() -> Option<String> {
    Some(local_app_data().join("Steam").to_string_lossy().into_owned())
}

pub fn installed_app_folders() -> Vec<PathBuf> {
    Vec::new()
}

pub fn find_titanfall2() -> Option<String> {
    super::find_steam_game("Titanfall2", titanfall::EXE_NAME)
}

// steam keeps a game's prefix in the library holding it
fn prefix(game: &Path) -> PathBuf {
    game.parent().unwrap().parent().unwrap().join("compatdata").join(titanfall::STEAM_APP_ID).join("pfx").join("drive_c")
}

// wine keeps the app's current version behind a junction that Linux sees under another name
pub fn has_ea_app(game: &Path) -> bool {
    prefix(game).join("Program Files").join("Electronic Arts").join("EA Desktop").is_dir()
}

pub fn open_ea_app(_game: &Path) -> Result<()> {
    unreachable!("the Frame has no EA app step")
}

pub fn titanfall2_app_data(game: &Path) -> PathBuf {
    prefix(game).join("users").join("steamuser").join("AppData").join("Local")
}

pub fn mark_executable(path: &Path) -> Result<()> {
    let mode = fs::metadata(path)?.permissions().mode();
    fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o111))?;
    Ok(())
}

pub fn hide_console(_command: &mut Command) {}

// play_vr.sh waits for the EA sign in and returns once the game started, its last line explains a failure
// the output goes to a file since wineserver outlives the script and would keep a pipe open
pub fn launch_titanfall2(game: &Path) -> Result<Child> {
    let frame = game.join(titanfall::PROFILE_NAME).join("frame");
    let log = frame.join("launch.log");
    let mut script = Command::new("bash").arg("-c").arg("exec \"$0\" menu > \"$1\" 2>&1").arg(frame.join("play_vr.sh")).arg(&log).spawn()?;
    let status = script.wait()?;
    if !status.success() {
        let text = fs::read_to_string(&log).unwrap_or_default();
        bail!("{}", text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("the launcher failed"));
    }
    Ok(script)
}

// play_vr.sh returns once the game started
pub fn has_titanfall2_window() -> bool {
    is_titanfall2_running()
}

// wine processes keep their windows path in the command line
pub fn is_titanfall2_running() -> bool {
    find_process_by(|command| command.contains("\\Titanfall2VRLauncher.exe") || command.contains("\\Titanfall2.exe")).is_some()
}

// the first process whose nul separated command line matches
pub fn find_process_by(matches: impl Fn(&str) -> bool) -> Option<u32> {
    fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid: u32 = entry.file_name().to_string_lossy().parse().ok()?;
        // exited while listing
        let command = fs::read(entry.path().join("cmdline")).ok()?;
        matches(&String::from_utf8_lossy(&command)).then_some(pid)
    })
}

pub fn find_process(name: &str) -> Option<u32> {
    fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid: u32 = entry.file_name().to_string_lossy().parse().ok()?;
        (fs::read_to_string(entry.path().join("comm")).ok()?.trim() == name).then_some(pid)
    })
}

pub fn process_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

pub fn kill_process(pid: u32) {
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

pub fn elevated_apps() -> Result<Vec<String>> {
    Ok(Vec::new())
}

pub fn grant_folder_access(path: &Path) -> Result<()> {
    bail!("{} isn't writable.", path.display())
}

pub fn free_space(path: &Path) -> Result<u64> {
    let path = CString::new(path.to_string_lossy().as_bytes())?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(stats.f_bavail as u64 * stats.f_frsize as u64)
}

// Big Walk, the only reader, is Windows only
pub fn product_version(_path: &Path) -> Option<String> {
    None
}

pub fn installer_release(manifest: &Manifest) -> Option<&ReleaseInfo> {
    manifest.installer_linux.as_ref()
}

// the running binary reads from its file, so a shell swaps it after exit and restarts with the same arguments
pub fn apply_update(package: Package) -> Result<()> {
    let exe = std::env::current_exe()?;
    let download = PathBuf::from(format!("{}.new", exe.display()));
    fs::copy(&package.path, &download)?;
    let mode = fs::metadata(&exe)?.permissions().mode();
    fs::set_permissions(&download, fs::Permissions::from_mode(mode | 0o100))?;
    let script = "pid=$1 exe=$2; shift 2; while kill -0 \"$pid\" 2> /dev/null; do sleep 0.2; done; mv -f \"$exe.new\" \"$exe\"; exec \"$exe\" \"$@\"";
    Command::new("/bin/sh").arg("-c").arg(script).arg("sh").arg(std::process::id().to_string()).arg(&exe).args(std::env::args().skip(1)).spawn().map_err(|error| anyhow!("couldn't restart: {error}"))?;
    Ok(())
}

pub fn run_command_line(args: &[String]) -> Option<i32> {
    crate::dashboard::run_launcher(args)
}
