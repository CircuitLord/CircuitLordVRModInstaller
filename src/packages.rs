use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::fs_util::{self, delete_relative, lowercase_set, normalize, resolve_inside};
use crate::manifest::ManifestMod;
use crate::repo::Package;

// written into the game folder so installs are tracked per game install
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct InstallRecord {
    pub id: String,
    pub version: String,
    pub runtime: Option<String>,
    pub northstar_version: Option<String>,
    // None is stable
    pub channel: Option<String>,
    pub custom: bool,
    pub files: Vec<String>,
}

// a directory entry has no name after its last separator
pub fn is_directory_entry(name: &str) -> bool {
    name.ends_with('/') || name.ends_with('\\')
}

// writes an entry over any existing file, linux keeps read only modes from zips so it unlinks first
pub fn extract_entry<R: io::Read + io::Seek>(archive: &mut zip::ZipArchive<R>, index: usize, destination: &Path) -> Result<()> {
    let mut entry = archive.by_index(index)?;
    fs::create_dir_all(destination.parent().unwrap())?;
    match fs::remove_file(destination) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let mut output = File::create(destination)?;
    io::copy(&mut entry, &mut output)?;
    #[cfg(unix)]
    if let Some(mode) = entry.unix_mode() {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(destination, fs::Permissions::from_mode((mode & 0o777) | 0o600))?;
    }
    Ok(())
}

// installs mod packages as zips that mirror the game folder layout
pub mod bepinex_packages {
    use super::*;

    const RUNTIME_PAYLOAD_PREFIX: &str = "bepinex\\patchers\\bigwalkvr.runtime\\";
    const DISTRIBUTION_METADATA: [&str; 4] = [".package.json", "manifest.json", "icon.png", "readme.md"];

    fn record_dir(game: &Path) -> PathBuf {
        game.join("UserData").join("BigWalkVRInstaller")
    }

    fn validate_id(id: &str) -> Result<()> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            bail!("invalid mod id: {id}");
        }
        Ok(())
    }

    fn record_path(game: &Path, id: &str) -> Result<PathBuf> {
        validate_id(id)?;
        resolve_inside(&record_dir(game), &format!("{id}.json"))
    }

    pub fn read_record(game: &Path, id: &str) -> Option<InstallRecord> {
        let path = record_path(game, id).ok()?;
        serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
    }

    pub fn read_records(game: &Path) -> Vec<InstallRecord> {
        let Ok(entries) = fs::read_dir(record_dir(game)) else { return Vec::new() };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json")))
            .filter_map(|path| read_record(game, &path.file_stem()?.to_string_lossy()))
            .collect()
    }

    pub fn install(game: &Path, package_info: &ManifestMod, package: &Package, channel: Option<&str>) -> Result<()> {
        validate_id(&package_info.id)?;
        let previous = read_record(game, &package_info.id);
        let preserve = lowercase_set(&package_info.preserve);
        let tokenize = lowercase_set(&package_info.tokenize);
        let mut written = Vec::new();

        let mut archive = package.open_zip()?;
        for index in 0..archive.len() {
            let name = archive.by_index_raw(index)?.name().to_string();
            if is_directory_entry(&name) {
                continue;
            }
            let relative = normalize(&name);
            if DISTRIBUTION_METADATA.contains(&relative.to_lowercase().as_str()) {
                continue;
            }
            let destination = resolve_inside(game, &relative)?;
            written.push(relative.clone());
            if preserve.contains(&relative.to_lowercase()) && destination.exists() {
                continue;
            }
            extract_entry(&mut archive, index, &destination)?;
            if tokenize.contains(&relative.to_lowercase()) {
                fill_tokens(&destination, game)?;
            }
        }
        if written.is_empty() {
            bail!("package is empty");
        }

        let written = include_deployed_paths(&written);
        // drop files the previous version shipped that this one dropped
        if let Some(previous) = previous {
            let current = lowercase_set(&written);
            for stale in include_deployed_paths(&previous.files).iter().filter(|path| !current.contains(&path.to_lowercase())) {
                delete_quietly(game, stale);
            }
        }

        write_record(game, &InstallRecord { id: package_info.id.clone(), version: package_info.version.clone(), runtime: Some("BepInEx".into()), channel: channel.map(Into::into), files: written, ..Default::default() })
    }

    pub fn uninstall(game: &Path, id: &str) -> Result<()> {
        validate_id(id)?;
        if let Some(record) = read_record(game, id) {
            for relative in include_deployed_paths(&record.files) {
                delete_quietly(game, &relative);
            }
        }
        let path = record_path(game, id)?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn clear_records(game: &Path) -> Result<()> {
        let directory = record_dir(game);
        if directory.exists() {
            fs::remove_dir_all(directory)?;
        }
        Ok(())
    }

    fn write_record(game: &Path, record: &InstallRecord) -> Result<()> {
        fs::create_dir_all(record_dir(game))?;
        fs_util::write_atomic(&record_path(game, &record.id)?, &serde_json::to_string(record)?)
    }

    // runtime payload files are also deployed beside the game exe
    fn include_deployed_paths(paths: &[String]) -> Vec<String> {
        let mut result = paths.to_vec();
        for path in paths {
            if path.to_lowercase().starts_with(RUNTIME_PAYLOAD_PREFIX) {
                result.push(path[RUNTIME_PAYLOAD_PREFIX.len()..].to_string());
            }
        }
        fs_util::distinct_ignore_case(result)
    }

    pub fn delete_quietly(game: &Path, relative: &str) {
        let _ = delete_relative(game, relative);
    }

    fn fill_tokens(path: &Path, game: &Path) -> Result<()> {
        let game = game.to_string_lossy();
        let text = fs::read_to_string(path)?;
        let text = text.replace("{{GAMEDIR_JSON}}", &game.replace('\\', "\\\\")).replace("{{GAMEDIR}}", &game);
        fs::write(path, text)?;
        Ok(())
    }
}

// install records for Titanfall 2 VR and its addons
pub mod owned_files {
    use super::*;

    fn directory(game: &Path) -> PathBuf {
        game.join(".circuitlord-vr-mods")
    }

    fn record_path(game: &Path, id: &str) -> Result<PathBuf> {
        resolve_inside(&directory(game), &format!("{id}.json"))
    }

    pub fn read(game: &Path, id: &str) -> Option<InstallRecord> {
        let path = record_path(game, id).ok()?;
        let text = fs::read_to_string(&path).ok()?;
        match serde_json::from_str(&text) {
            Ok(record) => Some(record),
            Err(error) => {
                crate::log::write(format!("unreadable install record {}: {error}", path.display()));
                None
            }
        }
    }

    pub fn ids(game: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(directory(game)) else { return Vec::new() };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json")))
            .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
            .collect()
    }

    pub fn write(game: &Path, record: &InstallRecord) -> Result<()> {
        fs::create_dir_all(directory(game))?;
        fs_util::write_atomic(&record_path(game, &record.id)?, &serde_json::to_string(record)?)
    }

    pub fn remove(game: &Path, id: &str) -> Result<()> {
        if let Some(record) = read(game, id) {
            for relative in &record.files {
                delete_relative(game, relative)?;
            }
        }
        let path = record_path(game, id)?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        let directory = directory(game);
        if fs::read_dir(&directory).is_ok_and(|mut entries| entries.next().is_none()) {
            fs::remove_dir(directory)?;
        }
        Ok(())
    }
}
