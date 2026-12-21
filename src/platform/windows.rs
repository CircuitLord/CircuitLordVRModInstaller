use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::{null, null_mut};

use anyhow::{Result, anyhow, bail};
use windows_sys::Win32::Foundation::*;
use windows_sys::core::BOOL;
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

use crate::fs_util::{canonical, has_file};
use crate::manifest::{Manifest, ReleaseInfo};
use crate::repo::Package;
use crate::titanfall;

pub const HAS_BIG_WALK: bool = true;
pub const APP_TITLE: &str = "CircuitLord's VR Mod Installer";
pub const TITANFALL2_TITLE: &str = "Titanfall 2 VR";
pub const IN_DASHBOARD: bool = false;
pub const EA_SIGN_IN_STEP: bool = true;
pub const ASSET_PATCHER_NAME: &str = "asset_patcher.exe";
// the package's frame/ folder is the Steam Frame launcher
pub const INSTALLS_FRAME_LAUNCHER: bool = false;
pub const TITANFALL2_LAUNCH_HINT: &str = "Make sure your OpenXR runtime (SteamVR, Virtual Desktop, Meta Link) is connected and running.";
pub const TEST_ELEVATED_APPS_ENVIRONMENT: &str = "CIRCUITLORD_TEST_ELEVATED_APPS";
const GRANT_ACCESS_ARGUMENT: &str = "--grant-game-folder-access";

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn known_folder(id: &windows_sys::core::GUID) -> PathBuf {
    unsafe {
        let mut path = null_mut();
        assert_eq!(SHGetKnownFolderPath(id, 0, null_mut(), &mut path), 0);
        let length = (0..).take_while(|&index| *path.add(index) != 0).count();
        let result = OsString::from_wide(std::slice::from_raw_parts(path, length));
        CoTaskMemFree(path as *const c_void);
        PathBuf::from(result)
    }
}

pub fn local_app_data() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData)
}

pub fn app_data() -> PathBuf {
    known_folder(&FOLDERID_RoamingAppData)
}

pub fn desktop() -> PathBuf {
    known_folder(&FOLDERID_Desktop)
}

// start menu programs folder
pub fn programs() -> PathBuf {
    known_folder(&FOLDERID_Programs)
}

pub fn home() -> PathBuf {
    known_folder(&FOLDERID_Profile)
}

pub fn registry_string(hive: winreg::HKEY, key: &str, name: &str) -> Option<String> {
    RegKey::predef(hive).open_subkey(key).ok()?.get_value::<String, _>(name).ok()
}

// matches .NET's Environment.OSVersion text
pub fn os_version() -> String {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").unwrap();
    let major: u32 = key.get_value("CurrentMajorVersionNumber").unwrap_or(10);
    let minor: u32 = key.get_value("CurrentMinorVersionNumber").unwrap_or(0);
    let build: String = key.get_value("CurrentBuildNumber").unwrap_or_default();
    format!("Microsoft Windows NT {major}.{minor}.{build}.0")
}

fn shell_open(file: &OsStr, parameters: Option<&str>) -> Result<()> {
    let file = wide(file);
    let parameters = parameters.map(wide);
    let result = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), file.as_ptr(), parameters.as_ref().map_or(null(), |parameters| parameters.as_ptr()), null(), SW_SHOWNORMAL) };
    if result as isize <= 32 {
        bail!("Windows couldn't open it (error {})", result as isize);
    }
    Ok(())
}

pub fn open_url(url: &str) -> Result<()> {
    shell_open(OsStr::new(url), None)
}

pub fn open_file(path: &Path) -> Result<()> {
    shell_open(path.as_os_str(), None)
}

pub fn open_folder(path: &Path) -> Result<()> {
    if !path.is_dir() {
        bail!("folder not found: {}", path.display());
    }
    Command::new("explorer.exe").arg(path).spawn()?;
    Ok(())
}

pub fn reveal_file(path: &Path) -> Result<()> {
    Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn()?;
    Ok(())
}

pub fn crash_report_directory() -> PathBuf {
    desktop()
}

// <Event> blocks of wevtutil's xml output as (time, data values)
fn query_events(log: &str, query: &str, count: usize) -> Vec<(String, Vec<String>)> {
    let mut command = Command::new("wevtutil");
    command.args(["qe", log, &format!("/q:{query}"), "/rd:true", &format!("/c:{count}"), "/f:xml"]);
    hide_console(&mut command);
    let Ok(output) = command.output() else { return Vec::new() };
    let text = String::from_utf8_lossy(&output.stdout);
    let attribute = |block: &str, name: &str| block.find(name).map(|start| block[start + name.len()..].split(['\'', '"']).next().unwrap_or("").to_string()).unwrap_or_default();
    text.split("<Event ")
        .skip(1)
        .map(|block| {
            let time = attribute(block, "SystemTime='");
            let mut data = Vec::new();
            let mut rest = block;
            while let Some(start) = rest.find("<Data") {
                rest = &rest[start + 5..];
                let end = rest.find('>').unwrap_or(rest.len());
                if rest[..end].ends_with('/') {
                    data.push(String::new());
                    rest = &rest[end..];
                    continue;
                }
                rest = &rest[(end + 1).min(rest.len())..];
                let close = rest.find("</Data>").unwrap_or(rest.len());
                data.push(unescape_xml(&rest[..close]));
                rest = &rest[close..];
            }
            (time, data)
        })
        .collect()
}

fn unescape_xml(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

// windows logs every crash, including fail fast exits that skip unity's crash handler
pub fn crash_events(exe_name: &str) -> Option<String> {
    let query = format!("*[System[Provider[@Name='Application Error'] and EventID=1000 and TimeCreated[timediff(@SystemTime) <= 2592000000]] and EventData[Data[@Name='AppName']='{exe_name}']]");
    let mut text = String::new();
    for (time, values) in query_events("Application", &query, 11) {
        let value = |index: usize| values.get(index).cloned().unwrap_or_default();
        text.push_str(&format!("{time} pid={} exception=0x{} module={} version={} offset=0x{} app={}\r\n", value(8), value(6), value(3), value(4), value(7), value(1)));
    }
    Some(text)
}

// display driver timeout resets, a hung GPU freezes the game before its driver crashes
pub fn gpu_reset_events() -> Option<String> {
    let query = "*[System[Provider[@Name='Display'] and EventID=4101 and TimeCreated[timediff(@SystemTime) <= 2592000000]]]";
    Some(query_events("System", query, 11).into_iter().map(|(time, values)| format!("{time} {}\r\n", values.join(" "))).collect())
}

pub fn steam_root() -> Option<String> {
    let registered = registry_string(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath").or_else(|| registry_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"));
    if let Some(path) = registered.filter(|path| !path.is_empty() && Path::new(path).is_dir()) {
        return Some(path);
    }
    let fallback = r"C:\Program Files (x86)\Steam";
    Path::new(fallback).is_dir().then(|| fallback.to_string())
}

pub fn steam_exe_path() -> Option<String> {
    let exe = Path::new(&steam_root()?).join("steam.exe");
    exe.is_file().then(|| exe.to_string_lossy().into_owned())
}

// folders the installed apps list names, games often register only their icon
pub fn installed_app_folders() -> Vec<PathBuf> {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const KEY_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut folders = Vec::new();
    for (hive, key) in [(HKEY_LOCAL_MACHINE, KEY), (HKEY_LOCAL_MACHINE, KEY_32), (HKEY_CURRENT_USER, KEY)] {
        let Ok(apps) = RegKey::predef(hive).open_subkey(key) else { continue };
        for app in apps.enum_keys().flatten().filter_map(|name| apps.open_subkey(name).ok()) {
            let path = |name: &str| app.get_value::<String, _>(name).ok().map(|value| PathBuf::from(value.split(',').next().unwrap().trim_matches('"'))).filter(|path| path.is_absolute());
            folders.extend(path("InstallLocation"));
            folders.extend(path("DisplayIcon").iter().flat_map(|icon| icon.ancestors().skip(1)).map(Path::to_path_buf));
        }
    }
    folders
}

// the EA app registers its install, Steam installs are found in the libraries
pub fn find_titanfall2() -> Option<String> {
    const KEY: &str = r"SOFTWARE\Respawn\Titanfall2";
    let registered = registry_string(HKEY_LOCAL_MACHINE, KEY, "Install Dir").or_else(|| registry_string(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\WOW6432Node\{KEY}"), "Install Dir"));
    if has_file(registered.as_deref(), titanfall::EXE_NAME) {
        return Some(canonical(&registered.unwrap()));
    }
    super::find_steam_game("Titanfall2", titanfall::EXE_NAME)
}

// same key OriginSDK and Northstar use to start the EA app
fn ea_app_path() -> Option<String> {
    registry_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Origin", "ClientPath")
}

pub fn has_ea_app(_game: &Path) -> bool {
    ea_app_path().is_some_and(|path| Path::new(&path).is_file())
}

// opens visibly so sign in happens on the desktop, Northstar starts it minimized
pub fn open_ea_app(_game: &Path) -> Result<()> {
    Command::new(ea_app_path().ok_or_else(|| anyhow!("EA app not found"))?).spawn()?;
    Ok(())
}

pub fn titanfall2_app_data(_game: &Path) -> PathBuf {
    local_app_data()
}

pub fn mark_executable(_path: &Path) -> Result<()> {
    Ok(())
}

pub fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub fn launch_titanfall2(game: &Path) -> Result<Child> {
    let mut command = titanfall::vr_command(game, &game.join(titanfall::PROFILE_NAME).join("tools").join("crash_monitor.exe"));
    command.raw_arg(titanfall::launch_arguments(game)?);
    Ok(command.spawn()?)
}

pub fn is_titanfall2_running() -> bool {
    !titanfall2_processes().is_empty()
}

fn titanfall2_processes() -> Vec<u32> {
    processes().into_iter().filter(|(_, name)| process_name_is(name, "Titanfall2") || process_name_is(name, "Titanfall2VRLauncher")).map(|(pid, _)| pid).collect()
}

// the launcher process starts long before the game opens its window
pub fn has_titanfall2_window() -> bool {
    let pids = titanfall2_processes();
    window_owners().iter().any(|pid| pids.contains(pid))
}

// processes owning a visible top level window, like .NET's MainWindowHandle
fn window_owners() -> Vec<u32> {
    unsafe extern "system" fn collect(window: HWND, state: LPARAM) -> BOOL {
        unsafe {
            let owners = &mut *(state as *mut Vec<u32>);
            if IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() {
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                owners.push(pid);
            }
        }
        1
    }
    let mut owners: Vec<u32> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut owners as *mut Vec<u32> as LPARAM) };
    owners
}

// (pid, exe file name) of every process
fn processes() -> Vec<(u32, String)> {
    let mut result = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return result;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let length = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            result.push((entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..length])));
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    result
}

// .NET process names drop the .exe
fn process_name_is(exe: &str, name: &str) -> bool {
    let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(exe);
    stem.eq_ignore_ascii_case(name)
}

pub fn find_process(name: &str) -> Option<u32> {
    processes().into_iter().find(|(_, exe)| process_name_is(exe, name)).map(|(pid, _)| pid)
}

pub fn process_alive(pid: u32) -> bool {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut code = 0;
        let alive = GetExitCodeProcess(process, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(process);
        alive
    }
}

pub fn kill_process(pid: u32) {
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !process.is_null() {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
    }
}

pub fn wait_for_exit(pid: u32) {
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        // already exited
        if process.is_null() {
            return;
        }
        WaitForSingleObject(process, INFINITE);
        CloseHandle(process);
    }
}

fn token_information<T>(process: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Result<Vec<u8>> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut length = 0;
        GetTokenInformation(token, class, null_mut(), 0, &mut length);
        let mut buffer = vec![0u8; length.max(std::mem::size_of::<T>() as u32) as usize];
        let ok = GetTokenInformation(token, class, buffer.as_mut_ptr() as *mut c_void, buffer.len() as u32, &mut length);
        CloseHandle(token);
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(buffer)
    }
}

pub fn is_elevated(pid: u32) -> Result<bool> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let information = token_information::<TOKEN_ELEVATION>(process, TokenElevation);
        CloseHandle(process);
        Ok((*(information?.as_ptr() as *const TOKEN_ELEVATION)).TokenIsElevated != 0)
    }
}

fn session_id(pid: u32) -> u32 {
    let mut session = u32::MAX;
    unsafe { ProcessIdToSessionId(pid, &mut session) };
    session
}

// apps running as admin keep VR from starting
pub fn elevated_apps() -> Result<Vec<String>> {
    if let Ok(test_apps) = std::env::var(TEST_ELEVATED_APPS_ENVIRONMENT).map(|apps| apps.trim().to_string()) && !test_apps.is_empty() {
        return Ok(test_apps.split(',').map(str::trim).filter(|app| !app.is_empty()).map(String::from).collect());
    }
    let current = std::process::id();
    let mut apps = Vec::new();
    if is_elevated(current)? {
        apps.push("Installer".to_string());
    }
    let all = processes();
    for (process, label) in [("steam", "Steam"), ("EADesktop", "EA app")] {
        let mut elevated = false;
        for (pid, _) in all.iter().filter(|(_, exe)| process_name_is(exe, process)) {
            if session_id(*pid) == session_id(current) && is_elevated(*pid)? {
                elevated = true;
            }
        }
        if elevated {
            apps.push(label.to_string());
        }
    }
    Ok(apps)
}

fn current_user_sid() -> String {
    unsafe {
        let information = token_information::<TOKEN_USER>(GetCurrentProcess(), TokenUser).unwrap();
        let user = &*(information.as_ptr() as *const TOKEN_USER);
        let mut text = null_mut();
        assert!(ConvertSidToStringSidW(user.User.Sid, &mut text) != 0);
        let length = (0..).take_while(|&index| *text.add(index) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text as *mut c_void);
        sid
    }
}

// one UAC prompt for this installer gives this user modify rights on the folder
pub fn grant_folder_access(path: &Path) -> Result<()> {
    let exe = wide(std::env::current_exe()?);
    let parameters = wide(format!("{GRANT_ACCESS_ARGUMENT} \"{}\" {}", path.display(), current_user_sid()));
    let verb = wide("runas");
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = parameters.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            if GetLastError() == ERROR_CANCELLED {
                bail!("the Windows prompt was declined, so the installer can't write to the game folder.");
            }
            return Err(std::io::Error::last_os_error().into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        if code != 0 {
            bail!("couldn't unlock {}.", path.display());
        }
    }
    Ok(())
}

// runs in the elevated copy, every file in the folder inherits the rule
fn apply_folder_access(path: &str, sid: &str) -> Result<()> {
    let mut command = Command::new("icacls");
    command.arg(path).arg("/grant").arg(format!("*{sid}:(OI)(CI)M")).arg("/Q");
    hide_console(&mut command);
    if !command.status()?.success() {
        bail!("icacls failed");
    }
    Ok(())
}

pub fn free_space(path: &Path) -> Result<u64> {
    let mut available = 0u64;
    if unsafe { GetDiskFreeSpaceExW(wide(path).as_ptr(), &mut available, null_mut(), null_mut()) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(available)
}

// the version resource's ProductVersion string
pub fn product_version(path: &Path) -> Option<String> {
    unsafe {
        let file = wide(path);
        let size = GetFileVersionInfoSizeW(file.as_ptr(), null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(file.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let query = |key: &str| -> Option<(*const c_void, u32)> {
            let mut pointer = null_mut();
            let mut length = 0;
            (VerQueryValueW(data.as_ptr() as *const c_void, wide(key).as_ptr(), &mut pointer, &mut length) != 0 && length > 0).then_some((pointer as *const c_void, length))
        };
        let mut languages = Vec::new();
        if let Some((pointer, length)) = query(r"\VarFileInfo\Translation") {
            let pairs = std::slice::from_raw_parts(pointer as *const u16, length as usize / 2);
            for pair in pairs.chunks(2).filter(|pair| pair.len() == 2) {
                languages.push(format!("{:04x}{:04x}", pair[0], pair[1]));
            }
        }
        languages.extend(["040904b0", "040904e4", "04090000"].map(String::from));
        for language in languages {
            if let Some((pointer, length)) = query(&format!(r"\StringFileInfo\{language}\ProductVersion")) {
                let text = std::slice::from_raw_parts(pointer as *const u16, length as usize);
                let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                return Some(String::from_utf16_lossy(&text[..end]));
            }
        }
        None
    }
}

pub fn installer_release(manifest: &Manifest) -> Option<&ReleaseInfo> {
    manifest.installer.as_ref()
}

// the downloaded setup waits for this process to exit, replaces the install and starts it again
pub fn apply_update(package: Package) -> Result<()> {
    // unique per attempt, an earlier setup may still be running
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let setup = std::env::temp_dir().join(format!("{}{stamp}.exe", crate::setup::TEMP_SETUP_PREFIX));
    std::fs::copy(&package.path, &setup)?;
    Command::new(setup).arg(crate::setup::UPDATE_ARGUMENT).arg(std::process::id().to_string()).spawn()?;
    Ok(())
}

pub fn show_message(text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(APP_TITLE).as_ptr(), flags) }
}

// the elevated copy started by grant_folder_access applies the rule and exits, then the setup and launcher arguments
pub fn run_command_line(args: &[String]) -> Option<i32> {
    if args.len() == 3 && args[0] == GRANT_ACCESS_ARGUMENT {
        return Some(if apply_folder_access(&args[1], &args[2]).is_ok() { 0 } else { 1 });
    }
    crate::setup::run(args)
}
