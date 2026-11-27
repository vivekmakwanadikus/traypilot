use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Database {
    pub executable: String,
    pub defaults_file: String,
    pub admin_executable: String,
    pub port: String,
    pub admin_user: String,
    pub password_env: String,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            executable: String::new(),
            defaults_file: String::new(),
            admin_executable: String::new(),
            port: "3306".into(),
            admin_user: "root".into(),
            password_env: "MYSQL_ADMIN_PASS".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub startup: [bool; 4],
    pub sign_in: bool,
    pub delay_seconds: String,
    pub mysql: Database,
    pub maria: Database,
    pub portal_url: String,
    pub portal_skip_tls_validation: bool,
    pub pwsh: String,
    pub auto_update: bool,
    pub repository: String,
    /// "system" | "light" | "dark"
    pub mode: String,
    /// "oxide" | "teal" | "ochre" | "indigo" | "green"
    pub accent: String,
}

impl Default for Config {
    fn default() -> Self {
        let database = |folder: &str, port: &str, env: &str| {
            let base = format!(r"C:\laragon\bin\mysql\{folder}");
            Database {
                executable: format!(r"{base}\bin\mysqld.exe"),
                defaults_file: format!(r"{base}\my.ini"),
                admin_executable: format!(r"{base}\bin\mysqladmin.exe"),
                port: port.into(),
                admin_user: "root".into(),
                password_env: env.into(),
            }
        };
        Self {
            startup: [true; 4],
            sign_in: true,
            delay_seconds: "15".into(),
            mysql: database("mysql-8.0.30-winx64", "3306", "MYSQL_ADMIN_PASS"),
            maria: database("mariadb-10.6.20-winx64", "3307", "MARIADB_ADMIN_PASS"),
            portal_url: "https://192.168.1.1:8090".into(),
            // Preserve the existing portal script's self-signed certificate behavior.
            portal_skip_tls_validation: true,
            pwsh: std::env::var("LOCALAPPDATA")
                .map(|p| format!(r"{p}\Microsoft\WindowsApps\pwsh.exe"))
                .unwrap_or_else(|_| "pwsh.exe".into()),
            auto_update: true,
            repository: option_env!("POWERSHELL_RUST_REPOSITORY")
                .unwrap_or("")
                .into(),
            mode: "system".into(),
            accent: "oxide".into(),
        }
    }
}

pub fn data_dir() -> Result<PathBuf> {
    ProjectDirs::from("", "", "powershell-rust")
        .map(|p| p.data_local_dir().to_owned())
        .context("Windows local application data directory unavailable")
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = data_dir()?.join("settings.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(path)?).context("Could not read settings.json")
    }

    pub fn validate(&self) -> Result<()> {
        let delay: u64 = self
            .delay_seconds
            .parse()
            .context("Startup delay must be a whole number")?;
        anyhow::ensure!(delay <= 3600, "Startup delay must be at most 3600 seconds");
        for db in [&self.mysql, &self.maria] {
            let port: u16 = db
                .port
                .parse()
                .context("Database port must be between 1 and 65535")?;
            anyhow::ensure!(port != 0, "Database port cannot be zero");
        }
        let url = url::Url::parse(&self.portal_url).context("Invalid portal URL")?;
        anyhow::ensure!(
            url.scheme() == "https" && url.host_str().is_some(),
            "Portal URL must use HTTPS"
        );
        anyhow::ensure!(
            url.username().is_empty() && url.password().is_none(),
            "Do not put credentials in the portal URL"
        );
        if !self.repository.is_empty() {
            let parts: Vec<_> = self.repository.split('/').collect();
            anyhow::ensure!(
                parts.len() == 2
                    && parts.iter().all(|p| !p.is_empty()
                        && p.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))),
                "Repository must be owner/repository"
            );
        }
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let dir = data_dir()?;
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("settings.json"), serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}
