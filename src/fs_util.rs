use std::collections::HashSet;
use std::fs;
use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};

use anyhow::{Result, bail};

// readers on the ui thread never see a half written file
pub fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, contents)?;
    fs::rename(&temp, path)?;
    Ok(())
}

pub fn has_file(folder: Option<&str>, name: &str) -> bool {
    folder.is_some_and(|folder| !folder.is_empty() && Path::new(folder).join(name).is_file())
}

fn names_match(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase() } else { a == b }
}

// the full path with ".." resolved without touching the disk
pub fn lexical_full(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut result = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => {}
            other => result.push(other),
        }
    }
    result
}

// the path with each folder name cased as on disk
pub fn canonical(path: &str) -> String {
    if path.is_empty() {
        return path.to_string();
    }
    let full = lexical_full(Path::new(path));
    let mut result = PathBuf::new();
    for component in full.components() {
        match component {
            Component::Prefix(prefix) => result.push(prefix.as_os_str().to_string_lossy().to_uppercase()),
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let on_disk = fs::read_dir(&result).ok().and_then(|entries| {
                    entries.flatten().find(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()) && names_match(&entry.file_name().to_string_lossy(), &name)).map(|entry| entry.file_name().to_string_lossy().into_owned())
                });
                result.push(on_disk.unwrap_or_else(|| name.into_owned()));
            }
            other => result.push(other),
        }
    }
    result.to_string_lossy().into_owned()
}

pub fn normalize(path: &str) -> String {
    let separated = path.replace('/', &MAIN_SEPARATOR.to_string());
    separated.trim_start_matches(MAIN_SEPARATOR).to_string()
}

fn starts_with_ignore_case(path: &str, prefix: &str) -> bool {
    path.len() >= prefix.len() && path.is_char_boundary(prefix.len()) && path[..prefix.len()].to_lowercase() == prefix.to_lowercase()
}

// keeps a malicious or malformed package from writing outside the game folder
pub fn resolve_inside(root: &Path, relative: &str) -> Result<PathBuf> {
    let root_text = lexical_full(root).to_string_lossy().trim_end_matches(MAIN_SEPARATOR).to_string() + &MAIN_SEPARATOR.to_string();
    let full = lexical_full(&Path::new(&root_text).join(normalize(relative)));
    if !starts_with_ignore_case(&full.to_string_lossy(), &root_text) {
        bail!("package tried to write outside the game folder: {relative}");
    }
    Ok(full)
}

pub fn delete_relative(root: &Path, relative: &str) -> Result<()> {
    let path = resolve_inside(root, relative)?;
    if path.is_file() {
        fs::remove_file(&path)?;
    }
    prune_empty_directories(root, path.parent());
    Ok(())
}

pub fn lowercase_set<'a>(paths: impl IntoIterator<Item = &'a String>) -> HashSet<String> {
    paths.into_iter().map(|path| normalize(path).to_lowercase()).collect()
}

pub fn remove_stale_files(root: &Path, previous: &[String], current: &[String]) -> Result<()> {
    let current = lowercase_set(current);
    for stale in previous.iter().map(|path| normalize(path)).filter(|path| !current.contains(&path.to_lowercase())) {
        delete_relative(root, &stale)?;
    }
    Ok(())
}

fn prune_empty_directories(root: &Path, mut directory: Option<&Path>) {
    let root = lexical_full(root);
    while let Some(current) = directory {
        let current_full = lexical_full(current);
        if current_full.as_os_str().is_empty() || names_match(&current_full.to_string_lossy(), &root.to_string_lossy()) {
            return;
        }
        let empty = fs::read_dir(current).is_ok_and(|mut entries| entries.next().is_none());
        if !empty || fs::remove_dir(current).is_err() {
            return;
        }
        directory = current.parent();
    }
}

// first case-insensitive distinct, in order
pub fn distinct_ignore_case(paths: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    paths.into_iter().filter(|path| seen.insert(path.to_lowercase())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escapes() {
        let root = std::env::temp_dir().join("fs-util-root");
        assert!(resolve_inside(&root, "a/b.txt").unwrap().starts_with(&root));
        assert!(resolve_inside(&root, "../escape.txt").is_err());
        assert!(resolve_inside(&root, "a/../../escape.txt").is_err());
        assert!(resolve_inside(&root, "/a.txt").is_ok());
    }
}
