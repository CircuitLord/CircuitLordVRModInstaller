use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::fs_util::{delete_relative, normalize, resolve_inside, write_atomic};
use crate::log;
use crate::packages::{extract_entry, is_directory_entry};
use crate::platform;
use crate::repo::{Package, sha256_file};

const INFO_NAME: &str = "mod.json";
// optional, shown on the mod's page
const NOTES_NAME: &str = "notes.txt";
// zip entries under this folder mirror the game folder
const PAYLOAD_PREFIX: &str = "game/";
const MAX_TEXT_SIZE: u64 = 1024 * 1024;
const GAME_TOKEN: &str = "{game}";

// mod.json at the root of a mod ZIP, the only place anything about its game is known
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModInfo {
    // stays the same from the first test build to the release
    pub id: String,
    pub name: String,
    pub version: String,
    // relative to the game folder, finds the game
    pub game_exe: String,
    #[serde(default)]
    pub launch: LaunchInfo,
}

// {game} in args and env is the game folder
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct LaunchInfo {
    // starts the game through Steam, which can't pass exe or env
    pub steam_app_id: Option<u32>,
    // relative to the game folder, None is the game's exe
    pub exe: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct InstalledFile {
    pub path: String,
    pub sha256: String,
    // the game's own file is kept in originals
    pub replaced: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CustomMod {
    pub info: ModInfo,
    pub game: PathBuf,
    // imported from a ZIP, false for releases from the download list
    pub custom: bool,
    // empty without a notes.txt
    pub notes: String,
    pub files: Vec<InstalledFile>,
}

impl ModInfo {
    fn validate(&self) -> Result<()> {
        if self.id.is_empty() || !self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            bail!("{INFO_NAME} has an invalid id: {}", self.id);
        }
        if self.name.trim().is_empty() || self.version.trim().is_empty() {
            bail!("{INFO_NAME} needs a name and a version");
        }
        for exe in [Some(&self.game_exe), self.launch.exe.as_ref()].into_iter().flatten() {
            if !exe.to_lowercase().ends_with(".exe") {
                bail!("{INFO_NAME} needs a path to an exe, not {exe}");
            }
            resolve_inside(&std::env::temp_dir(), exe)?;
        }
        if self.launch.steam_app_id.is_some() && (self.launch.exe.is_some() || !self.launch.env.is_empty()) {
            bail!("{INFO_NAME} can't use steamAppId together with exe or env");
        }
        Ok(())
    }

    // process name without .exe
    pub fn process_name(&self) -> String {
        Path::new(&normalize(&self.game_exe)).file_stem().unwrap().to_string_lossy().into_owned()
    }
}

impl CustomMod {
    pub fn has_game(&self) -> bool {
        self.game.join(normalize(&self.info.game_exe)).is_file()
    }

    // game updates and antivirus can remove files
    pub fn is_intact(&self) -> bool {
        self.files.iter().all(|file| self.game.join(&file.path).is_file())
    }
}

pub fn store() -> PathBuf {
    platform::local_app_data().join("BigWalkVRInstaller").join("CustomMods")
}

fn record_path(store: &Path, id: &str) -> PathBuf {
    store.join(id).join("record.json")
}

// the installed ZIP, kept for reinstalls and moving to another game folder
pub fn stored_package(store: &Path, id: &str) -> PathBuf {
    store.join(id).join("package.zip")
}

pub fn read(store: &Path, id: &str) -> Option<CustomMod> {
    let path = record_path(store, id);
    let text = fs::read_to_string(&path).ok()?;
    match serde_json::from_str(&text) {
        Ok(record) => Some(record),
        Err(error) => {
            log::write(format!("unreadable install record {}: {error}", path.display()));
            None
        }
    }
}

pub fn read_all(store: &Path) -> Vec<CustomMod> {
    let mut mods: Vec<CustomMod> = fs::read_dir(store).into_iter().flatten().flatten().filter_map(|entry| read(store, &entry.file_name().to_string_lossy())).collect();
    mods.sort_by_key(|installed| installed.info.name.to_lowercase());
    mods
}

// None when the ZIP lacks the file
fn read_text(package: &Package, name: &str) -> Result<Option<String>> {
    let mut archive = package.open_zip()?;
    let Some(index) = archive.index_for_name(name) else { return Ok(None) };
    let mut text = String::new();
    archive.by_index(index)?.take(MAX_TEXT_SIZE).read_to_string(&mut text).with_context(|| format!("Couldn't read {name}"))?;
    // notepad can save a byte order mark
    Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
}

pub fn read_info(package: &Package) -> Result<ModInfo> {
    let json = read_text(package, INFO_NAME)?.ok_or_else(|| anyhow!("This ZIP isn't a mod for this installer, it has no {INFO_NAME}."))?;
    let info: ModInfo = serde_json::from_str(&json).with_context(|| format!("Couldn't read {INFO_NAME}. The mod may need a newer installer"))?;
    info.validate()?;
    Ok(info)
}

pub fn install(store: &Path, package: &Package, game: &Path, custom: bool) -> Result<CustomMod> {
    let info = read_info(package)?;
    log::write(format!("installing {} {} into {} custom={custom}", info.id, info.version, game.display()));
    let staging = store.join(format!("{}.staging", info.id));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    let result = install_staged(store, &staging, info, package, game, custom);
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    result
}

fn install_staged(store: &Path, staging: &Path, info: ModInfo, package: &Package, game: &Path, custom: bool) -> Result<CustomMod> {
    // everything unpacks before the game folder changes
    fs::create_dir_all(staging)?;
    let notes = read_text(package, NOTES_NAME)?.unwrap_or_default().trim().to_string();
    let mut files = unpack(package, &staging.join("files"))?;
    fs::copy(&package.path, staging.join("package.zip"))?;
    for other in read_all(store).iter().filter(|other| other.info.id != info.id && other.game == game) {
        if let Some(file) = files.iter().find(|file| other.files.iter().any(|owned| owned.path.eq_ignore_ascii_case(&file.path))) {
            bail!("{} also installs {}. Uninstall it first.", other.info.name, file.path);
        }
    }

    uninstall(store, &info.id)?;
    let home = store.join(&info.id);
    fs::rename(staging, &home)?;
    for file in &mut files {
        let destination = resolve_inside(game, &file.path)?;
        if destination.is_file() {
            let original = home.join("originals").join(&file.path);
            fs::create_dir_all(original.parent().unwrap())?;
            fs::copy(&destination, original)?;
            file.replaced = true;
        }
    }
    // recorded before copying, so a failed copy can still be uninstalled
    let installed = CustomMod { info, game: game.to_path_buf(), custom, notes, files };
    write_atomic(&record_path(store, &installed.info.id), &serde_json::to_string(&installed)?)?;
    let unpacked = home.join("files");
    for file in &installed.files {
        copy_over(&unpacked.join(&file.path), &resolve_inside(game, &file.path)?)?;
    }
    fs::remove_dir_all(unpacked)?;
    Ok(installed)
}

fn unpack(package: &Package, directory: &Path) -> Result<Vec<InstalledFile>> {
    let mut archive = package.open_zip()?;
    let mut files: Vec<InstalledFile> = Vec::new();
    for index in 0..archive.len() {
        let name = archive.by_index_raw(index)?.name().replace('\\', "/");
        let Some(relative) = name.strip_prefix(PAYLOAD_PREFIX).filter(|_| !is_directory_entry(&name)) else { continue };
        let destination = resolve_inside(directory, relative)?;
        // without any .. the archive had
        let path = destination.strip_prefix(directory)?.to_string_lossy().into_owned();
        if files.iter().any(|file| file.path.eq_ignore_ascii_case(&path)) {
            bail!("The ZIP has {path} twice.");
        }
        extract_entry(&mut archive, index, &destination)?;
        files.push(InstalledFile { sha256: sha256_file(&destination)?, path, replaced: false });
    }
    if files.is_empty() {
        bail!("The ZIP has no files in its {PAYLOAD_PREFIX} folder.");
    }
    Ok(files)
}

fn copy_over(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination.parent().unwrap())?;
    if destination.exists() {
        fs::remove_file(destination).with_context(|| format!("Couldn't replace {}", destination.display()))?;
    }
    fs::copy(source, destination).with_context(|| format!("Couldn't write {}", destination.display()))?;
    Ok(())
}

// files changed since the install belong to the game or the player and stay
pub fn uninstall(store: &Path, id: &str) -> Result<()> {
    let home = store.join(id);
    if let Some(installed) = read(store, id).filter(|installed| installed.game.is_dir()) {
        for file in &installed.files {
            let destination = resolve_inside(&installed.game, &file.path)?;
            if destination.is_file() {
                if sha256_file(&destination)? != file.sha256 {
                    log::write(format!("kept changed file {}", destination.display()));
                    continue;
                }
                delete_relative(&installed.game, &file.path)?;
            }
            if file.replaced {
                copy_over(&home.join("originals").join(&file.path), &destination)?;
            }
        }
    }
    if home.exists() {
        fs::remove_dir_all(home)?;
    }
    Ok(())
}

pub fn launch(installed: &CustomMod) -> Result<()> {
    let launch = &installed.info.launch;
    let folder = installed.game.to_string_lossy();
    let fill = |text: &String| text.replace(GAME_TOKEN, &folder);
    let mut command = match launch.steam_app_id {
        Some(app_id) => {
            let mut steam = Command::new(platform::steam_exe_path().ok_or_else(|| anyhow!("Steam isn't installed"))?);
            steam.arg("-applaunch").arg(app_id.to_string());
            steam
        }
        None => {
            let exe = resolve_inside(&installed.game, launch.exe.as_ref().unwrap_or(&installed.info.game_exe))?;
            let mut direct = Command::new(&exe);
            direct.current_dir(exe.parent().unwrap());
            direct
        }
    };
    command.args(launch.args.iter().map(fill)).envs(launch.env.iter().map(|(name, value)| (name, fill(value))));
    log::write(format!("launch {command:?}"));
    command.spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const INFO: &str = r#"{ "id": "test-mod", "name": "Test", "version": "1.0", "gameExe": "bin/Game.exe" }"#;

    struct Sandbox {
        root: PathBuf,
    }

    impl Sandbox {
        fn new(name: &str) -> Sandbox {
            let root = std::env::temp_dir().join(format!("custom-mods-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let sandbox = Sandbox { root };
            sandbox.write_game("bin/Game.exe", "game");
            sandbox
        }

        fn store(&self) -> PathBuf {
            self.root.join("store")
        }

        fn game(&self) -> PathBuf {
            self.root.join("game")
        }

        fn write_game(&self, path: &str, text: &str) {
            let path = self.game().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn read_game(&self, path: &str) -> Option<String> {
            fs::read_to_string(self.game().join(path)).ok()
        }

        fn package(&self, info: &str, files: &[(&str, &str)]) -> Package {
            let path = self.root.join("mod.zip");
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for (name, text) in [(INFO_NAME, info)].iter().chain(files) {
                zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
            Package::local(path)
        }

        fn install(&self, info: &str, files: &[(&str, &str)]) -> Result<CustomMod> {
            install(&self.store(), &self.package(info, files), &self.game(), true)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn updates_in_place_and_restores_originals() {
        let sandbox = Sandbox::new("update");
        sandbox.write_game("bin/proxy.dll", "original");
        sandbox.install(INFO, &[("game/bin/proxy.dll", "one"), ("game/mod/old.txt", "old"), ("readme.txt", "x")]).unwrap();
        assert_eq!(sandbox.read_game("bin/proxy.dll").unwrap(), "one");
        assert!(sandbox.read_game("readme.txt").is_none());

        sandbox.install(&INFO.replace("1.0", "1.1"), &[("game/bin/proxy.dll", "two"), ("game/new.txt", "new"), ("notes.txt", "\u{feff}try this\r\nthen that\r\n")]).unwrap();
        let mods = read_all(&sandbox.store());
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].notes, "try this\r\nthen that");
        assert_eq!(mods[0].info.version, "1.1");
        assert!(mods[0].is_intact() && mods[0].has_game());
        assert_eq!(sandbox.read_game("bin/proxy.dll").unwrap(), "two");
        assert!(!sandbox.game().join("mod").exists());

        uninstall(&sandbox.store(), "test-mod").unwrap();
        assert_eq!(sandbox.read_game("bin/proxy.dll").unwrap(), "original");
        assert!(sandbox.read_game("new.txt").is_none() && sandbox.read_game("bin/Game.exe").is_some());
        assert!(read_all(&sandbox.store()).is_empty());
    }

    #[test]
    fn reinstalls_from_the_stored_package() {
        let sandbox = Sandbox::new("reinstall");
        let installed = sandbox.install(INFO, &[("game/a.dll", "a")]).unwrap();
        fs::remove_file(sandbox.game().join("a.dll")).unwrap();
        assert!(!installed.is_intact());
        let package = Package::local(stored_package(&sandbox.store(), "test-mod"));
        assert!(install(&sandbox.store(), &package, &sandbox.game(), true).unwrap().is_intact());
    }

    #[test]
    fn keeps_files_the_game_changed() {
        let sandbox = Sandbox::new("changed");
        sandbox.write_game("data.bin", "v1");
        sandbox.install(INFO, &[("game/data.bin", "modded")]).unwrap();
        sandbox.write_game("data.bin", "v2");
        uninstall(&sandbox.store(), "test-mod").unwrap();
        assert_eq!(sandbox.read_game("data.bin").unwrap(), "v2");
    }

    #[test]
    fn refuses_bad_packages_before_touching_the_game() {
        let sandbox = Sandbox::new("bad");
        sandbox.install(INFO, &[("game/a.dll", "a")]).unwrap();
        assert!(sandbox.install(INFO, &[("game/a.dll", "b"), ("game/../../escape.txt", "x")]).is_err());
        assert!(sandbox.install(INFO, &[("a.dll", "b")]).is_err());
        assert!(sandbox.install(&INFO.replace("test-mod", "other"), &[("game/A.dll", "b")]).unwrap_err().to_string().contains("Uninstall it first"));
        assert!(sandbox.install(&INFO.replace("test-mod", "../x"), &[("game/b.dll", "b")]).is_err());
        assert!(sandbox.install(&INFO.replace("bin/Game.exe", "../Game.exe"), &[("game/b.dll", "b")]).is_err());
        assert!(sandbox.install(&INFO.replace("\"version\"", "\"verison\""), &[("game/b.dll", "b")]).is_err());
        assert_eq!(sandbox.read_game("a.dll").unwrap(), "a");
        assert_eq!(read_all(&sandbox.store()).len(), 1);
        assert_eq!(fs::read_dir(sandbox.store()).unwrap().count(), 1);
    }

    #[test]
    fn reads_launch_settings() {
        let sandbox = Sandbox::new("launch");
        let with_launch = |launch: &str| INFO.replace(" }", &format!(r#", "launch": {launch} }}"#));
        let info = read_info(&sandbox.package(&with_launch(r#"{ "args": ["{game}/x"], "env": { "MOD": "1" } }"#), &[])).unwrap();
        assert_eq!((info.launch.args[0].as_str(), info.launch.env["MOD"].as_str(), info.process_name().as_str()), ("{game}/x", "1", "Game"));
        assert!(read_info(&sandbox.package(&with_launch(r#"{ "steamAppId": 1, "env": { "MOD": "1" } }"#), &[])).is_err());
    }
}
