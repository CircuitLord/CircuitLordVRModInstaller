use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::fs_util::{canonical, has_file, normalize};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

pub fn find_steam_game(folder_name: &str, exe_name: &str) -> Option<String> {
    steam_libraries()
        .into_iter()
        .map(|library| Path::new(&library).join("steamapps").join("common").join(folder_name).to_string_lossy().into_owned())
        .find(|candidate| has_file(Some(candidate), exe_name))
        .map(|path| canonical(&path))
}

// the folder of an installed game holding this exe, from Steam's libraries and the system's app list
pub fn find_game(exe: &str) -> Option<PathBuf> {
    let steam = steam_libraries().into_iter().flat_map(|library| std::fs::read_dir(Path::new(&library).join("steamapps").join("common"))).flatten().flatten().map(|entry| entry.path());
    let exe = normalize(exe);
    steam.chain(installed_app_folders()).find(|folder| folder.join(&exe).is_file()).map(|folder| canonical(&folder.to_string_lossy()).into())
}

pub fn can_write_folder(folder: &Path) -> Result<bool> {
    let probe = folder.join(".circuitlord-write-test");
    match std::fs::write(&probe, "") {
        Ok(()) => {
            std::fs::remove_file(probe)?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(false),
        Err(error) => Err(error.into()),
    }
}

// so installs, launches, and the game's own logs work without admin
pub fn unlock_folder(folder: &Path) -> Result<()> {
    grant_folder_access(folder)?;
    if !can_write_folder(folder)? {
        bail!("{} is still read only after unlocking it.", folder.display());
    }
    Ok(())
}

fn steam_libraries() -> Vec<String> {
    let Some(steam) = steam_root() else { return Vec::new() };
    let mut libraries = vec![steam.clone()];
    let Ok(text) = std::fs::read_to_string(Path::new(&steam).join("steamapps").join("libraryfolders.vdf")) else { return libraries };
    libraries.extend(vdf_paths(&text).into_iter().filter(|path| Path::new(path).is_dir()));
    libraries
}

// "path"  "D:\\SteamLibrary" values, escaped backslashes unescaped
fn vdf_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("\"path\"") {
        rest = &rest[start + 6..];
        let trimmed = rest.trim_start();
        if !trimmed.starts_with('"') || trimmed.len() == rest.len() {
            continue;
        }
        let value = &trimmed[1..];
        let Some(end) = value.find('"').filter(|&end| end > 0 && !value[..end].contains('\n')) else { continue };
        paths.push(value[..end].replace("\\\\", "\\"));
        rest = &value[end + 1..];
    }
    paths
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_library_paths() {
        let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}";
        assert_eq!(super::vdf_paths(text), ["C:\\Program Files (x86)\\Steam", "D:\\SteamLibrary"]);
    }
}
