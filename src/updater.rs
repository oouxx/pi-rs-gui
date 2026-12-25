use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine as _;
use flate2::read::GzDecoder;
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc::UnboundedSender;

const UPDATE_ENDPOINT: &str =
    "https://github.com/oouxx/pi-rs-gui/releases/latest/download/latest.json";
const PUBLIC_KEY: &str = "RWT7kYAhC10UB7iCDkjLOkIcFMYRDG+w/SnJZi5eOuFBIWkNEi6d2FaM";

#[derive(Clone, Debug, Deserialize)]
struct UpdateManifest {
    version: String,
    #[serde(default, alias = "body")]
    notes: String,
    #[serde(default)]
    pub_date: String,
    platforms: HashMap<String, ManifestPlatform>,
}

#[derive(Clone, Debug, Deserialize)]
struct ManifestPlatform {
    signature: String,
    url: String,
}

#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub version: String,
    pub date: String,
    pub notes: String,
    pub url: String,
    pub signature: String,
}

pub enum UpdateEvent {
    Progress { downloaded: u64, total: Option<u64> },
    Failed(String),
}

fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn platform_key() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "darwin-aarch64"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "darwin-x86_64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x86_64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-aarch64"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x86_64"
    } else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        "windows-aarch64"
    } else {
        "unknown"
    }
}

fn parse_version(value: &str) -> Vec<u64> {
    value
        .trim()
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map(|part| {
            part.split(|ch: char| !ch.is_ascii_digit())
                .next()
                .unwrap_or("")
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

fn is_newer(remote: &str, current: &str) -> bool {
    let remote = parse_version(remote);
    let current = parse_version(current);
    let len = remote.len().max(current.len());
    for index in 0..len {
        let left = remote.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

fn endpoint() -> String {
    std::env::var("PI_GUI_UPDATE_ENDPOINT")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| UPDATE_ENDPOINT.to_string())
}

fn user_agent() -> String {
    format!("pi-rs-gui/{}", current_version())
}

pub async fn check_for_update() -> Result<Option<UpdateInfo>, String> {
    let client = reqwest::Client::builder()
        .user_agent(user_agent())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| format!("could not initialize HTTP client: {error}"))?;
    let response = client
        .get(endpoint())
        .send()
        .await
        .map_err(|error| format!("could not check for updates: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "update server returned HTTP {}",
            response.status().as_u16()
        ));
    }
    let manifest: UpdateManifest = response
        .json()
        .await
        .map_err(|error| format!("invalid update manifest: {error}"))?;
    if manifest.version.trim().is_empty() {
        return Err("update manifest has no version".to_string());
    }
    if !is_newer(&manifest.version, current_version()) {
        return Ok(None);
    }
    let platform = platform_key();
    let entry = manifest
        .platforms
        .get(platform)
        .ok_or_else(|| format!("no update artifact published for {platform}"))?;
    if !entry.url.starts_with("https://") {
        return Err("update artifact URL must use HTTPS".to_string());
    }
    if entry.signature.trim().is_empty() {
        return Err("update artifact has no signature".to_string());
    }
    Ok(Some(UpdateInfo {
        version: manifest.version,
        date: manifest.pub_date,
        notes: manifest.notes,
        url: entry.url.clone(),
        signature: entry.signature.clone(),
    }))
}

pub async fn download_and_install(
    info: UpdateInfo,
    events: UnboundedSender<UpdateEvent>,
) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "pi-rs-gui-update-{}",
        uuid::Uuid::new_v4()
    ));
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|error| format!("could not create update directory: {error}"))?;
    let archive = dir.join(artifact_filename(&info.url));
    let result = async {
        download_artifact(&info, &archive, &events).await?;
        let verify_path = archive.clone();
        let signature = info.signature.clone();
        let version = info.version.clone();
        tokio::task::spawn_blocking(move || verify_signature(&verify_path, &signature, &version))
            .await
            .map_err(|error| format!("verification task failed: {error}"))??;
        let install_path = archive.clone();
        let install_dir = dir.clone();
        let install_version = info.version.clone();
        tokio::task::spawn_blocking(move || {
            install_and_restart(&install_path, &install_version, &install_dir)
        })
        .await
        .map_err(|error| format!("install task failed: {error}"))?
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
    result
}

fn artifact_filename(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let name = without_query
        .rsplit('/')
        .next()
        .unwrap_or("update.bin");
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "update.bin".to_string()
    } else {
        cleaned
    }
}

async fn download_artifact(
    info: &UpdateInfo,
    path: &Path,
    events: &UnboundedSender<UpdateEvent>,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .user_agent(user_agent())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|error| format!("could not initialize HTTP client: {error}"))?;
    let mut response = client
        .get(&info.url)
        .send()
        .await
        .map_err(|error| format!("download failed: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "download failed: HTTP {}",
            response.status().as_u16()
        ));
    }
    let total = response.content_length();
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|error| format!("could not create update file: {error}"))?;
    let mut downloaded = 0u64;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let _ = events.send(UpdateEvent::Progress { downloaded, total });
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("download failed: {error}"))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|error| format!("could not write update file: {error}"))?;
        downloaded += chunk.len() as u64;
        if last_report.elapsed() >= Duration::from_millis(100) || Some(downloaded) == total {
            let _ = events.send(UpdateEvent::Progress { downloaded, total });
            last_report = Instant::now();
        }
    }
    file.flush()
        .await
        .map_err(|error| format!("could not flush update file: {error}"))?;
    file.sync_all()
        .await
        .map_err(|error| format!("could not persist update file: {error}"))?;
    let _ = events.send(UpdateEvent::Progress { downloaded, total });
    Ok(())
}

fn decode_signature_text(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("untrusted comment:") {
        return Ok(format!("{trimmed}\n"));
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .map_err(|error| format!("invalid update signature encoding: {error}"))?;
    String::from_utf8(decoded).map_err(|error| format!("invalid update signature text: {error}"))
}

fn verify_signature(path: &Path, raw_signature: &str, version: &str) -> Result<(), String> {
    let signature_text = decode_signature_text(raw_signature)?;
    let public_key = PublicKey::from_base64(PUBLIC_KEY)
        .map_err(|error| format!("invalid updater public key: {error}"))?;
    let signature = Signature::decode(&signature_text)
        .map_err(|error| format!("invalid update signature: {error}"))?;
    let trusted = signature.trusted_comment();
    if let Some((_, rest)) = trusted.split_once("version:") {
        let embedded = rest.split_whitespace().next().unwrap_or("");
        if !embedded.is_empty() && embedded != version {
            return Err(format!(
                "update signature is for version {embedded}, expected {version}"
            ));
        }
    }
    let mut verifier = public_key
        .verify_stream(&signature)
        .map_err(|error| format!("unsupported update signature: {error}"))?;
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("could not read update file: {error}"))?;
    let mut buffer = [0u8; 65536];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("could not read update file: {error}"))?;
        if read == 0 {
            break;
        }
        verifier.update(&buffer[..read]);
    }
    verifier
        .finalize()
        .map_err(|error| format!("update signature verification failed: {error}"))
}

fn extract_tar_gz(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive_path)
        .map_err(|error| format!("could not open update archive: {error}"))?;
    let decoder = GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    std::fs::create_dir_all(dest)
        .map_err(|error| format!("could not create extract directory: {error}"))?;
    let entries = archive
        .entries()
        .map_err(|error| format!("invalid update archive: {error}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| format!("invalid update archive entry: {error}"))?;
        let unpacked = entry
            .unpack_in(dest)
            .map_err(|error| format!("could not extract update archive: {error}"))?;
        if !unpacked {
            return Err("update archive contains an unsafe path".to_string());
        }
    }
    Ok(())
}

fn find_entry(root: &Path, predicate: &dyn Fn(&Path) -> bool, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(root).ok()?;
    let mut dirs = vec![];
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = entry.file_type().ok()?;
        if predicate(&path) {
            return Some(path);
        }
        if file_type.is_dir() {
            dirs.push(path);
        }
    }
    for dir in dirs {
        if let Some(found) = find_entry(&dir, predicate, depth - 1) {
            return Some(found);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_all(&path, &target)?;
        } else if file_type.is_symlink() {
            let link = std::fs::read_link(&path)?;
            symlink(&link, &target)?;
        } else {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn install_and_restart(
    archive: &Path,
    _version: &str,
    temp_dir: &Path,
) -> Result<(), String> {
    let current = std::env::current_exe()
        .map_err(|error| format!("could not locate running application: {error}"))?;
    let current = current.canonicalize().unwrap_or(current);
    let bundle = current
        .ancestors()
        .find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("app"))
        .ok_or_else(|| {
            "updates require running from the packaged macOS app bundle".to_string()
        })?
        .to_path_buf();
    let extract = temp_dir.join("extract");
    extract_tar_gz(archive, &extract)?;
    let new_app = find_entry(
        &extract,
        &|path| {
            path.is_dir() && path.extension().and_then(|ext| ext.to_str()) == Some("app")
        },
        3,
    )
    .ok_or_else(|| "update archive does not contain an .app bundle".to_string())?;
    if !new_app
        .join("Contents")
        .join("MacOS")
        .join("pi-rs-gui")
        .is_file()
    {
        return Err("update app bundle has no pi-rs-gui executable".to_string());
    }
    let parent = bundle
        .parent()
        .ok_or_else(|| "could not resolve app bundle location".to_string())?;
    let name = bundle
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "pi-rs-gui.app".to_string());
    let pid = std::process::id();
    let staged = parent.join(format!(".{name}.new-{pid}"));
    let backup = parent.join(format!(".{name}.old-{pid}"));
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&backup);
    copy_dir_all(&new_app, &staged)
        .map_err(|error| format!("could not stage the new application: {error}"))?;
    std::fs::rename(&bundle, &backup)
        .map_err(|error| format!("could not move the current application aside: {error}"))?;
    if let Err(error) = std::fs::rename(&staged, &bundle) {
        let _ = std::fs::rename(&backup, &bundle);
        let _ = std::fs::remove_dir_all(&staged);
        return Err(format!("could not install the new application: {error}"));
    }
    let _ = std::fs::remove_dir_all(&backup);
    let _ = std::fs::remove_dir_all(temp_dir);
    std::process::Command::new("open")
        .arg("-n")
        .arg(&bundle)
        .spawn()
        .map_err(|error| format!("update installed but relaunch failed: {error}"))?;
    std::process::exit(0);
}

#[cfg(target_os = "linux")]
fn install_and_restart(
    archive: &Path,
    _version: &str,
    temp_dir: &Path,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    if std::env::var_os("APPIMAGE").is_some() {
        return Err(
            "self-update is not supported for AppImage builds; download the release archive manually"
                .to_string(),
        );
    }
    let current = std::env::current_exe()
        .map_err(|error| format!("could not locate running application: {error}"))?;
    let extract = temp_dir.join("extract");
    extract_tar_gz(archive, &extract)?;
    let binary = find_entry(
        &extract,
        &|path| {
            path.file_name().and_then(|name| name.to_str()) == Some("pi-rs-gui") && path.is_file()
        },
        3,
    )
    .ok_or_else(|| "update archive does not contain the pi-rs-gui executable".to_string())?;
    let mut magic = [0u8; 4];
    std::fs::File::open(&binary)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map_err(|error| format!("could not read update executable: {error}"))?;
    if &magic != b"\x7fELF" {
        return Err("update archive does not contain a Linux executable".to_string());
    }
    let parent = current
        .parent()
        .ok_or_else(|| "could not resolve executable directory".to_string())?;
    let staged = parent.join(format!(".pi-rs-gui.new-{}", std::process::id()));
    std::fs::copy(&binary, &staged)
        .map_err(|error| format!("could not stage the new executable: {error}"))?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("could not set executable permissions: {error}"))?;
    if let Err(error) = std::fs::rename(&staged, &current) {
        let _ = std::fs::remove_file(&staged);
        return Err(format!("could not replace the executable: {error}"));
    }
    let _ = std::fs::remove_dir_all(temp_dir);
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    std::process::Command::new(&current)
        .args(args)
        .spawn()
        .map_err(|error| format!("update installed but relaunch failed: {error}"))?;
    std::process::exit(0);
}

#[cfg(target_os = "windows")]
fn install_and_restart(
    archive: &Path,
    _version: &str,
    _temp_dir: &Path,
) -> Result<(), String> {
    let mut magic = [0u8; 2];
    std::fs::File::open(archive)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map_err(|error| format!("could not read update installer: {error}"))?;
    if &magic != b"MZ" {
        return Err("update artifact is not a Windows installer".to_string());
    }
    let path = archive
        .to_string_lossy()
        .replace('\'', "''");
    let script = format!(
        "Start-Sleep -Seconds 2; Start-Process -FilePath '{path}' -ArgumentList '/SILENT','/SUPPRESSMSGBOXES','/NORESTART','/CLOSEAPPLICATIONS'"
    );
    std::process::Command::new("powershell")
        .arg("-NoProfile")
        .arg("-WindowStyle")
        .arg("Hidden")
        .arg("-Command")
        .arg(&script)
        .spawn()
        .map_err(|error| format!("update downloaded but installer launch failed: {error}"))?;
    std::process::exit(0);
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn install_and_restart(
    _archive: &Path,
    _version: &str,
    _temp_dir: &Path,
) -> Result<(), String> {
    Err("automatic updates are not supported on this platform".to_string())
}
