use std::fs::File;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use minisign::{KeyAlgorithm, PublicKey, SecretKeyBox};

fn load_key_text(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("untrusted comment:") {
        return Ok(trimmed.to_string());
    }
    let compact: String = trimmed.chars().filter(|ch| !ch.is_whitespace()).collect();
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(compact) {
        if let Ok(text) = String::from_utf8(bytes) {
            if text.trim_start().starts_with("untrusted comment:") {
                return Ok(text);
            }
        }
    }
    if let Ok(text) = std::fs::read_to_string(trimmed) {
        if text.trim_start().starts_with("untrusted comment:") {
            return Ok(text);
        }
    }
    Err("TAURI_SIGNING_PRIVATE_KEY is not a minisign secret key".to_string())
}

fn decrypt_key(text: &str) -> Result<minisign::SecretKey, String> {
    let password = std::env::var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD").ok();
    match password {
        Some(password) => {
            let key_box = SecretKeyBox::from_string(text)
                .map_err(|error| format!("invalid signing key: {error}"))?;
            match key_box.clone().into_secret_key(Some(password)) {
                Ok(key) => Ok(key),
                Err(error) if error.to_string().contains("not encrypted") => key_box
                    .into_unencrypted_secret_key()
                    .map_err(|error| format!("invalid signing key: {error}")),
                Err(error) => Err(format!("could not decrypt signing key: {error}")),
            }
        }
        None => {
            let key_box = SecretKeyBox::from_string(text)
                .map_err(|error| format!("invalid signing key: {error}"))?;
            match key_box.clone().into_unencrypted_secret_key() {
                Ok(key) => Ok(key),
                Err(_) => key_box
                    .into_secret_key(Some(String::new()))
                    .map_err(|error| format!("could not decrypt signing key: {error}")),
            }
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("updater-sign: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        return Err("usage: updater-sign <artifact> <version> [signature-output]".to_string());
    }
    let artifact = &args[0];
    let version = &args[1];
    let output = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| format!("{artifact}.sig"));
    let key_env = std::env::var("TAURI_SIGNING_PRIVATE_KEY")
        .map_err(|_| "TAURI_SIGNING_PRIVATE_KEY is not set".to_string())?;
    let key_text = load_key_text(&key_env)?;
    let secret = decrypt_key(&key_text)?;
    if secret.algorithm() != KeyAlgorithm::Ed25519 {
        return Err("the updater signing key must be an Ed25519 minisign key".to_string());
    }
    let public = PublicKey::from_secret_key(&secret)
        .map_err(|error| format!("could not derive public key: {error}"))?;
    let file_name = Path::new(artifact)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| "artifact has no file name".to_string())?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock error: {error}"))?
        .as_secs();
    let trusted_comment = format!("timestamp:{timestamp}\tfile:{file_name}\tversion:{version}");
    let file = File::open(artifact)
        .map_err(|error| format!("could not open {artifact}: {error}"))?;
    let signature = minisign::sign(
        Some(&public),
        &secret,
        file,
        Some(&trusted_comment),
        Some("signature from pi-rs-gui updater key"),
    )
    .map_err(|error| format!("could not sign {artifact}: {error}"))?;
    let text = signature.into_string();
    let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    std::fs::write(&output, format!("{encoded}\n"))
        .map_err(|error| format!("could not write {output}: {error}"))?;
    println!("{output}");
    Ok(())
}
