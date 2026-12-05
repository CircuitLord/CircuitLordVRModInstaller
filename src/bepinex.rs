use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Result, bail};

use crate::fs_util::resolve_inside;
use crate::packages::{bepinex_packages, extract_entry, is_directory_entry};
use crate::platform;
use crate::repo::Package;

const SUPPORTED_PRODUCT_VERSION: &str = "6.0.0-be.755";
const DEPLOYED_RUNTIME_FILES: [&str; 14] = [
    "BigWalkVR.Native.dll",
    "openvr_api.dll",
    "phonon.dll",
    "bigwalkvr.vrmanifest",
    "bigwalkvr_actions.json",
    "bindings_knuckles.json",
    "bindings_oculus_touch.json",
    "Big Walk_Data\\Plugins\\x86_64\\XRSDKOpenVR.dll",
    "Big Walk_Data\\Plugins\\x86_64\\openvr_api.dll",
    "Big Walk_Data\\UnitySubsystems\\XRSDKOpenVR\\UnitySubsystemsManifest.json",
    "Big Walk_Data\\StreamingAssets\\SteamVR\\OpenVRSettings.asset",
    "Big Walk_Data\\Plugins\\x86_64\\XRSDKOpenXR.dll",
    "Big Walk_Data\\Plugins\\x86_64\\openxr_loader.dll",
    "Big Walk_Data\\UnitySubsystems\\XRSDKOpenXR\\UnitySubsystemsManifest.json",
];
const FILES: [&str; 4] = ["winhttp.dll", "doorstop_config.ini", ".doorstop_version", "changelog.txt"];
const MIGRATED_KEYS: [&str; 6] = ["SnapTurn", "SnapTurnDegrees", "SmoothTurnSpeed", "DevCameraMode", "LeftHandCamera", "CameraStabilization"];

pub struct LoaderMigration {
    pub migrated: bool,
    pub details: String,
}

pub fn is_installed(game: &Path) -> bool {
    game.join("winhttp.dll").is_file() && product_version(game).eq_ignore_ascii_case(SUPPORTED_PRODUCT_VERSION)
}

pub fn is_melon_loader_installed(game: &Path) -> bool {
    game.join("version.dll").is_file() && game.join("MelonLoader").is_dir()
}

pub fn has_unknown_bootstrap(game: &Path) -> bool {
    game.join("version.dll").is_file() && !game.join("MelonLoader").is_dir()
}

pub fn installed_version(game: &Path) -> Option<String> {
    Some(product_version(game)).filter(|version| !version.is_empty())
}

fn product_version(game: &Path) -> String {
    let dll = game.join("BepInEx").join("core").join("BepInEx.Core.dll");
    if !dll.is_file() {
        return String::new();
    }
    let version = platform::product_version(&dll).unwrap_or_default();
    version.split('+').next().unwrap().to_string()
}

pub fn remove(game: &Path) -> Result<()> {
    remove_melon_loader_files(game)?;
    for relative in DEPLOYED_RUNTIME_FILES {
        bepinex_packages::delete_quietly(game, relative);
    }
    for name in FILES {
        let path = game.join(name);
        if path.is_file() {
            fs::remove_file(path)?;
        }
    }
    let directory = game.join("BepInEx");
    if directory.is_dir() {
        fs::remove_dir_all(directory)?;
    }
    Ok(())
}

pub fn extract(game: &Path, package: &Package) -> Result<LoaderMigration> {
    if has_unknown_bootstrap(game) {
        bail!("version.dll is active but is not part of a complete MelonLoader install. Remove or identify it before installing BepInEx.");
    }
    let migration = migrate_melon_loader(game)?;
    const PREFIX: &str = "BepInExPack/";
    let mut archive = package.open_zip()?;
    for index in 0..archive.len() {
        let name = archive.by_index_raw(index)?.name().to_string();
        if is_directory_entry(&name) || !name.starts_with(PREFIX) {
            continue;
        }
        let destination = resolve_inside(game, &name[PREFIX.len()..])?;
        extract_entry(&mut archive, index, &destination)?;
    }
    Ok(migration)
}

fn migrate_melon_loader(game: &Path) -> Result<LoaderMigration> {
    if !is_melon_loader_installed(game) {
        return Ok(LoaderMigration { migrated: false, details: String::new() });
    }
    remove(game)?;
    bepinex_packages::clear_records(game)?;
    migrate_preferences(game)?;
    Ok(LoaderMigration { migrated: true, details: "MelonLoader and its mods were removed. BigWalkVR settings were migrated to BepInEx.".into() })
}

fn remove_melon_loader_files(game: &Path) -> Result<()> {
    for name in ["version.dll", "dobby.dll", "NOTICE.txt"] {
        let path = game.join(name);
        if path.is_file() {
            fs::remove_file(path)?;
        }
    }
    for name in ["MelonLoader", "Mods", "Plugins", "UserLibs"] {
        let path = game.join(name);
        if path.is_dir() {
            fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

fn migrate_preferences(game: &Path) -> Result<()> {
    let source = game.join("UserData").join("MelonPreferences.cfg");
    let Ok(text) = fs::read_to_string(&source) else { return Ok(()) };
    let mut values = HashMap::new();
    let mut in_category = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_category = line.eq_ignore_ascii_case("[BigWalkVR]");
            continue;
        }
        if !in_category {
            continue;
        }
        let Some(separator) = line.find('=').filter(|&separator| separator >= 1) else { continue };
        let key = line[..separator].trim();
        if let Some(known) = MIGRATED_KEYS.iter().find(|known| known.eq_ignore_ascii_case(key)) {
            values.insert(*known, line[separator + 1..].trim().to_string());
        }
    }
    if values.is_empty() {
        return Ok(());
    }
    let destination = game.join("BepInEx").join("config").join("com.circuit.bigwalkvr.cfg");
    fs::create_dir_all(destination.parent().unwrap())?;
    let newline = if cfg!(windows) { "\r\n" } else { "\n" };
    let mut output = format!("[BigWalkVR]{newline}{newline}");
    for key in MIGRATED_KEYS {
        if let Some(value) = values.get(key) {
            output.push_str(&format!("{key} = {value}{newline}"));
        }
    }
    fs::write(destination, output)?;
    Ok(())
}
