use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    anyhow::ensure!(
        args.len() == 5 || (args.len() == 2 && args[1] == "--public-key"),
        "Usage: release-manifest INSTALLER VERSION OWNER/REPO OUTPUT_DIRECTORY | --public-key"
    );
    let secret = STANDARD.decode(
        std::env::var("UPDATE_SIGNING_KEY")
            .context("Set UPDATE_SIGNING_KEY (base64-encoded 32-byte Ed25519 seed)")?,
    )?;
    let seed: [u8; 32] = secret
        .try_into()
        .map_err(|_| anyhow::anyhow!("Signing seed must have 32 bytes"))?;
    let key = SigningKey::from_bytes(&seed);
    let public = STANDARD.encode(key.verifying_key().to_bytes());
    if args.len() == 2 {
        println!("{public}");
        return Ok(());
    }
    if let Some(expected) = option_env!("POWERSHELL_RUST_UPDATE_KEY") {
        anyhow::ensure!(
            expected.trim() == public,
            "Signing seed does not match the application's update verification key"
        );
    }
    let version = semver::Version::parse(args[2].trim_start_matches('v'))?.to_string();
    let manifest = serde_json::json!({"version": version, "repository": args[3],
        "sha256": hex::encode(Sha256::digest(std::fs::read(&args[1])?)), "asset_name": "TrayPilot-setup.exe"});
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    let out = std::path::Path::new(&args[4]);
    std::fs::create_dir_all(out)?;
    std::fs::write(
        out.join("update.json.sig"),
        STANDARD.encode(key.sign(&bytes).to_bytes()),
    )?;
    std::fs::write(out.join("update.json"), bytes)?;
    println!(
        "Release manifest signed. Public verification key: {}",
        STANDARD.encode(key.verifying_key().to_bytes())
    );
    Ok(())
}
