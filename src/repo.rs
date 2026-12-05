use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::log;
use crate::manifest::Manifest;

// unpublished builds for local testing, packages in it may be file URLs
pub static LOCAL_MANIFEST: LazyLock<Option<String>> = LazyLock::new(|| std::env::var("CIRCUITLORD_LOCAL_MANIFEST").ok());

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .user_agent("CircuitLordVRModInstaller")
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build()
        .into()
});

// a downloaded or local package file, temporary downloads are deleted when dropped
pub struct Package {
    pub path: PathBuf,
    temporary: bool,
}

impl Package {
    pub fn local(path: PathBuf) -> Package {
        Package { path, temporary: false }
    }

    pub fn open_zip(&self) -> Result<zip::ZipArchive<BufReader<File>>> {
        Ok(zip::ZipArchive::new(BufReader::new(File::open(&self.path)?)).with_context(|| format!("{} isn't a valid ZIP", self.path.display()))?)
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        if self.temporary {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn fetch_manifest(url: &str) -> Result<Manifest> {
    let json = match LOCAL_MANIFEST.as_deref() {
        Some(local) => fs::read_to_string(local)?,
        None => {
            require_https(url)?;
            // cache buster, raw.githubusercontent holds manifests for a few minutes
            let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
            let bust = format!("{url}{}t={seconds}", if url.contains('?') { "&" } else { "?" });
            AGENT.get(&bust).call()?.body_mut().read_to_string()?
        }
    };
    Manifest::parse(&json)
}

// every cause on its own line
pub fn describe_error(error: &anyhow::Error) -> String {
    error.chain().map(|cause| cause.to_string()).collect::<Vec<_>>().join("\n")
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex(&hasher.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("download requires a valid SHA-256 hash");
    }
    Ok(())
}

fn require_https(url: &str) -> Result<()> {
    if !url.to_lowercase().starts_with("https://") {
        bail!("URL must use HTTPS: {url}");
    }
    Ok(())
}

// file:///C:/a%20b -> C:/a b
fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:///")?;
    let rest = if cfg!(windows) { rest.to_string() } else { format!("/{rest}") };
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%' && index + 2 < bytes.len()).then(|| std::str::from_utf8(&bytes[index + 1..index + 3]).ok().and_then(|digits| u8::from_str_radix(digits, 16).ok())).flatten();
        if let Some(value) = escaped {
            decoded.push(value);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(decoded).ok()?))
}

pub fn download(url: &str, expected_sha256: &str, progress: &dyn Fn(f64)) -> Result<Package> {
    download_into(&std::env::temp_dir(), url, expected_sha256, progress)
}

// streams to a file beside the destination while hashing, so large packages never sit in memory
fn download_into(directory: &Path, url: &str, expected_sha256: &str, progress: &dyn Fn(f64)) -> Result<Package> {
    validate_sha256(expected_sha256)?;
    log::write(format!("download {url}"));

    if LOCAL_MANIFEST.is_some() && let Some(path) = file_url_path(url) {
        let actual = sha256_file(&path)?;
        log::write(format!("local package {}, sha256 {actual}", path.display()));
        if !actual.eq_ignore_ascii_case(expected_sha256) {
            bail!("sha256 mismatch for {url}");
        }
        progress(1.0);
        return Ok(Package::local(path));
    }

    require_https(url)?;
    let mut response = AGENT.get(url).call()?;
    let total = response.body().content_length().unwrap_or(0);
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    fs::create_dir_all(directory)?;
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let package = Package { path: directory.join(format!("CircuitLordVRModInstaller-{nanos}.download")), temporary: true };
    let mut file = File::create(&package.path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut read_total = 0u64;
    let mut reported = -1i64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])?;
        hasher.update(&buffer[..read]);
        read_total += read as u64;
        // a report per percent keeps the ui thread idle
        if total > 0 && (read_total * 100 / total) as i64 != reported {
            reported = (read_total * 100 / total) as i64;
            progress(read_total as f64 / total as f64);
        }
    }
    file.flush()?;
    drop(file);

    let actual = hex(&hasher.finalize());
    log::write(format!("downloaded {read_total} bytes, sha256 {actual}"));
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        bail!("sha256 mismatch for {url}");
    }
    Ok(package)
}

// keeps only the latest package in the directory, so updates skip an unchanged download
pub fn cached_download(url: &str, expected_sha256: &str, directory: &Path, progress: &dyn Fn(f64)) -> Result<Package> {
    let path = directory.join(format!("{}.zip", expected_sha256.to_lowercase()));
    if path.exists() && sha256_file(&path)?.eq_ignore_ascii_case(expected_sha256) {
        log::write(format!("using verified cache {}", path.display()));
        progress(1.0);
        return Ok(Package::local(path));
    }
    let mut download = download_into(directory, url, expected_sha256, progress)?;
    if !download.temporary {
        return Ok(download);
    }
    for entry in fs::read_dir(directory)?.flatten() {
        if entry.path() != download.path {
            fs::remove_file(entry.path())?;
        }
    }
    fs::rename(&download.path, &path)?;
    download.temporary = false;
    Ok(Package::local(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_urls() {
        let path = file_url_path("file:///C:/Users/a%20b/x.zip").unwrap();
        if cfg!(windows) {
            assert_eq!(path, PathBuf::from("C:/Users/a b/x.zip"));
        }
    }
}
