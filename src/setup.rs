use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::Result;
use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_YESNO};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::platform::{self, hide_console, show_message};
use crate::{VERSION, log, version};

// the downloaded exe installs itself into InstallDir, the installed copy is the app the shortcuts start
pub const UPDATE_ARGUMENT: &str = "--update";
pub const UNINSTALL_ARGUMENT: &str = "--uninstall";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\CircuitLordVRModInstaller";
const EXE_NAME: &str = "CircuitLordVRModInstaller.exe";
// updates start the downloaded exe from %TEMP% as CircuitLordVRModInstallerSetup-<stamp>.exe
pub const TEMP_SETUP_PREFIX: &str = "CircuitLordVRModInstallerSetup-";
// 2.0.10 and 2.0.11 unpack updates into app-<version> beside their launcher
const APP_DIR_PREFIX: &str = "app-";

pub fn install_dir() -> PathBuf {
    platform::local_app_data().join("Programs").join("CircuitLordVRModInstaller")
}

fn installed_exe() -> PathBuf {
    install_dir().join(EXE_NAME)
}

fn same_path(a: &Path, b: &Path) -> bool {
    crate::fs_util::lexical_full(a).to_string_lossy().to_lowercase() == crate::fs_util::lexical_full(b).to_string_lossy().to_lowercase()
}

fn shortcuts() -> [PathBuf; 2] {
    let name = format!("{}.lnk", platform::APP_TITLE);
    [platform::programs().join(&name), platform::desktop().join(&name)]
}

// None runs the app
pub fn run(args: &[String]) -> Option<i32> {
    if args.len() == 1 && args[0] == UNINSTALL_ARGUMENT {
        uninstall();
        return Some(0);
    }
    // this installer and 2.0.9 and older update by starting the downloaded setup with their process id
    let updating = args.len() == 2 && args[0] == UPDATE_ARGUMENT;
    if updating {
        platform::wait_for_exit(args[1].parse().unwrap());
    }
    let current = std::env::current_exe().unwrap();
    // dev builds run in place
    if cfg!(debug_assertions) {
        return None;
    }
    if !updating && same_path(&current, &installed_exe()) {
        std::thread::spawn(remove_leftovers);
        return None;
    }
    match install(updating, &current) {
        Ok(()) => Some(0),
        Err(error) => {
            log::error("setup failed", &error);
            show_message(&format!("Couldn't install {}. Close it if it's open and try again.\n\n{error}", platform::APP_TITLE), MB_ICONERROR);
            Some(1)
        }
    }
}

fn installed_version() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(UNINSTALL_KEY).ok()?.get_value("DisplayVersion").ok()
}

fn install(updating: bool, current: &Path) -> Result<()> {
    // started by the 2.0.10 or 2.0.11 launcher from app-<version>, which already registered this version
    let from_app_folder = current.parent().is_some_and(|folder| folder.parent().is_some_and(|parent| same_path(parent, &install_dir())) && folder.file_name().unwrap().to_string_lossy().starts_with(APP_DIR_PREFIX));
    let installed_current = installed_exe().is_file() && installed_version().is_some_and(|installed| !version::is_newer(VERSION, &installed));
    log::write(format!("setup from {} updating={updating} from_app_folder={from_app_folder} installed={:?}", current.display(), installed_version()));
    if updating || from_app_folder || !installed_current {
        fs::create_dir_all(install_dir())?;
        let installed = installed_exe();
        // a running exe can be renamed but not replaced, the app deletes the old one on a later start
        let old = install_dir().join(format!("{EXE_NAME}.{}.old", std::process::id()));
        let renamed = installed.exists();
        if renamed {
            retry_while_locked(|| fs::rename(&installed, &old))?;
        }
        if let Err(error) = retry_while_locked(|| fs::copy(current, &installed).map(|_| ())) {
            // leave the previous version installed
            if renamed {
                fs::rename(&old, &installed)?;
            }
            return Err(error.into());
        }
        if !updating && !from_app_folder {
            create_shortcuts()?;
        }
        register()?;
    }
    Command::new(installed_exe()).current_dir(install_dir()).spawn()?;
    Ok(())
}

// antivirus scans files right after they change and an updating app takes a moment to exit
fn retry_while_locked(mut action: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for attempt in 0.. {
        match action() {
            Err(_) if attempt < 20 => std::thread::sleep(Duration::from_millis(500)),
            result => return result,
        }
    }
    unreachable!()
}

// older layouts, app folders, renamed exes and update setups, anything still running goes on a later start
fn remove_leftovers() {
    let mut leftovers: Vec<PathBuf> = fs::read_dir(install_dir()).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| !same_path(path, &installed_exe())).collect();
    let previous = install_dir().with_extension("old");
    if previous.exists() {
        leftovers.push(previous);
    }
    leftovers.extend(fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.file_name().unwrap().to_string_lossy().starts_with(TEMP_SETUP_PREFIX)));
    for path in leftovers {
        let removed = retry_while_locked(|| if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) });
        log::write(format!("removed leftover {}: {}", path.display(), removed.map_or_else(|error| error.to_string(), |_| "ok".into())));
    }
}

fn create_shortcuts() -> Result<()> {
    for path in shortcuts() {
        let mut link = mslnk::ShellLink::new(installed_exe())?;
        link.set_working_dir(Some(install_dir().to_string_lossy().into_owned()));
        link.create_lnk(&path)?;
    }
    Ok(())
}

fn register() -> Result<()> {
    // leftovers from older layouts go on the next start, the install is this one exe
    let size = fs::metadata(installed_exe())?.len();
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(UNINSTALL_KEY)?;
    let exe = installed_exe().to_string_lossy().into_owned();
    key.set_value("DisplayName", &platform::APP_TITLE)?;
    key.set_value("DisplayVersion", &VERSION)?;
    key.set_value("Publisher", &"CircuitLord")?;
    key.set_value("DisplayIcon", &exe)?;
    key.set_value("InstallLocation", &install_dir().to_string_lossy().into_owned())?;
    key.set_value("EstimatedSize", &((size / 1024) as u32))?;
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)?;
    key.set_value("UninstallString", &format!("\"{exe}\" {UNINSTALL_ARGUMENT}"))?;
    Ok(())
}

// game and mod files stay, the install folder goes once this process exits
fn uninstall() {
    if show_message(&format!("Uninstall {}? Installed mods stay in your games.", platform::APP_TITLE), MB_YESNO | MB_ICONQUESTION) != IDYES {
        return;
    }
    for shortcut in shortcuts() {
        let _ = fs::remove_file(shortcut);
    }
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(UNINSTALL_KEY);
    let script = format!("Wait-Process -Id {} -ErrorAction SilentlyContinue; Remove-Item -LiteralPath '{}' -Recurse -Force", std::process::id(), install_dir().display().to_string().replace('\'', "''"));
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &script]).current_dir(std::env::temp_dir());
    hide_console(&mut command);
    command.spawn().unwrap();
}
