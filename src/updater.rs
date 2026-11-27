use crate::config;
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::blocking::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::PathBuf, time::Duration};

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}
#[derive(Deserialize)]
pub struct Manifest {
    pub version: String,
    pub repository: String,
    pub sha256: String,
    pub asset_name: String,
}
pub struct VerifiedUpdate {
    pub version: String,
    sha256: String,
    url: String,
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("TrayPilot/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout(Duration::from_secs(120))
        .build()?)
}
fn fetch(client: &Client, url: &str, limit: u64) -> Result<Vec<u8>> {
    let response = client.get(url).send()?.error_for_status()?;
    let mut bytes = Vec::new();
    response.take(limit + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= limit,
        "Release asset exceeds size limit"
    );
    Ok(bytes)
}

fn verify_manifest(bytes: &[u8], signature: &str, key: &str) -> Result<Manifest> {
    let key_bytes: [u8; 32] = STANDARD
        .decode(key.trim())
        .context("Invalid update public key")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("Update public key must contain 32 bytes"))?;
    let key = VerifyingKey::from_bytes(&key_bytes)?;
    let signature = STANDARD.decode(signature.trim())?;
    let signature = Signature::from_slice(&signature)?;
    key.verify_strict(bytes, &signature)
        .context("Release signature verification failed")?;
    let manifest: Manifest = serde_json::from_slice(bytes)?;
    let hash = hex::decode(&manifest.sha256)?;
    anyhow::ensure!(hash.len() == 32, "Invalid installer hash");
    Ok(manifest)
}

pub fn check(repository: &str) -> Result<Option<VerifiedUpdate>> {
    anyhow::ensure!(
        !repository.is_empty(),
        "Set the public GitHub owner/repository in Settings once it exists"
    );
    let key = option_env!("POWERSHELL_RUST_UPDATE_KEY").unwrap_or("");
    anyhow::ensure!(
        !key.is_empty(),
        "This build has no release verification key; signed updates are not configured yet"
    );
    let client = client()?;
    let release: Release = serde_json::from_slice(&fetch(
        &client,
        &format!("https://api.github.com/repos/{repository}/releases/latest"),
        1_000_000,
    )?)?;
    let latest = semver::Version::parse(release.tag_name.trim_start_matches('v'))?;
    let current = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
    if latest <= current {
        return Ok(None);
    }
    let asset = |name: &str| -> Result<&Asset> {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .context(format!("Release missing {name}"))
    };
    let manifest_bytes = fetch(&client, &asset("update.json")?.browser_download_url, 16_384)?;
    let signature = fetch(
        &client,
        &asset("update.json.sig")?.browser_download_url,
        1024,
    )?;
    let manifest = verify_manifest(&manifest_bytes, std::str::from_utf8(&signature)?, key)?;
    anyhow::ensure!(
        manifest.repository == repository && manifest.version == latest.to_string(),
        "Release manifest does not match this repository/version"
    );
    anyhow::ensure!(
        manifest.asset_name == "TrayPilot-setup.exe",
        "Unexpected installer asset name"
    );
    Ok(Some(VerifiedUpdate {
        version: manifest.version,
        sha256: manifest.sha256,
        url: asset(&manifest.asset_name)?.browser_download_url.clone(),
    }))
}

pub fn download(update: &VerifiedUpdate) -> Result<PathBuf> {
    let bytes = fetch(&client()?, &update.url, 200 * 1024 * 1024)?;
    anyhow::ensure!(
        hex::encode(Sha256::digest(&bytes)).eq_ignore_ascii_case(&update.sha256),
        "Installer checksum mismatch"
    );
    let directory = config::data_dir()?.join("updates");
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("TrayPilot-{}.exe", update.version));
    fs::write(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn signed_manifest_rejects_tampering() {
        let key = SigningKey::from_bytes(&[42; 32]);
        let public = STANDARD.encode(key.verifying_key().to_bytes());
        let bytes = br#"{"version":"0.2.0","repository":"test/app","sha256":"0000000000000000000000000000000000000000000000000000000000000000","asset_name":"TrayPilot-setup.exe"}"#;
        let signature = STANDARD.encode(key.sign(bytes).to_bytes());
        assert!(verify_manifest(bytes, &signature, &public).is_ok());
        let mut tampered = bytes.to_vec();
        tampered[13] = b'9';
        assert!(verify_manifest(&tampered, &signature, &public).is_err());
        assert!(verify_manifest(
            bytes,
            &signature,
            &STANDARD.encode(SigningKey::from_bytes(&[1; 32]).verifying_key().to_bytes())
        )
        .is_err());
    }
}
