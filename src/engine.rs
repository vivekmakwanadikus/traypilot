use crate::{
    config::{self, Config, Database},
    platform, updater,
};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    net::{SocketAddr, TcpStream},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

pub const NAMES: [&str; 4] = ["MySQL", "MariaDB", "Sophos login", "PowerShell helper"];

/// True when an engine status string means the component is up.
pub fn is_active(status: &str) -> bool {
    status.starts_with("Running")
        || status.starts_with("Logged in")
        || status.starts_with("Started")
}

/// Keep `since` in step with `status`: stamp the local time when a component becomes active,
/// clear it when it stops being active.
fn stamp_since(status: &[String; 4], since: &mut [Option<String>; 4], now: &str) {
    for (s, t) in status.iter().zip(since.iter_mut()) {
        match (is_active(s), t.is_some()) {
            (true, false) => *t = Some(now.to_owned()),
            (false, true) => *t = None,
            _ => (),
        }
    }
}
pub enum Command {
    Start(usize),
    Stop(usize),
    Save(Box<Config>),
    CheckUpdate,
    InstallUpdate,
    Quit(bool),
}
#[derive(Debug, Clone)]
pub enum Event {
    Log(String),
    /// Status strings, and the local "HH:MM" each active component came up.
    Status([String; 4], [Option<String>; 4]),
    Saved(Box<Config>),
    SaveFailed(String),
    Update(String, bool),
    Exit,
}

struct Engine {
    config: Config,
    children: [Option<Child>; 4],
    status: [String; 4],
    since: [Option<String>; 4],
    events: Sender<Event>,
    update: Option<updater::VerifiedUpdate>,
    log: Option<std::fs::File>,
}

pub fn spawn(config: Config, startup: bool, resume: bool) -> (Sender<Command>, Receiver<Event>) {
    let (tx, commands) = mpsc::channel();
    let (events, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut engine = Engine {
            config,
            children: std::array::from_fn(|_| None),
            status: std::array::from_fn(|_| "Stopped".into()),
            since: Default::default(),
            events,
            update: None,
            log: None,
        };
        if let Ok(dir) = config::data_dir().and_then(|d| {
            fs::create_dir_all(&d)?;
            Ok(d)
        }) {
            let path = dir.join("app.log");
            if path
                .metadata()
                .map(|m| m.len() > 2_000_000)
                .unwrap_or(false)
            {
                let _ = fs::remove_file(dir.join("app.previous.log"));
                let _ = fs::rename(&path, dir.join("app.previous.log"));
            }
            engine.log = OpenOptions::new().append(true).create(true).open(path).ok();
        }
        engine.log("Application started. Credentials are never written to logs.");
        if let Err(e) = platform::set_autostart(engine.config.sign_in) {
            engine.fail("Sign-in registration", e);
        }
        let mut startup_at = startup.then(|| {
            Instant::now() + Duration::from_secs(engine.config.delay_seconds.parse().unwrap_or(15))
        });
        let mut resume_set = None;
        if resume {
            match config::data_dir().and_then(|d| {
                let path = d.join("resume.json");
                let running: [bool; 4] = serde_json::from_slice(&fs::read(&path)?)?;
                fs::remove_file(path)?;
                Ok(running)
            }) {
                Ok(set) => {
                    resume_set = Some(set);
                    startup_at = Some(Instant::now());
                }
                Err(e) => engine.fail("Restore after update", e),
            }
        }
        let mut next_check = Instant::now() + Duration::from_secs(30);
        loop {
            match commands.recv_timeout(Duration::from_millis(500)) {
                Ok(Command::Start(i)) => engine.start(i),
                Ok(Command::Stop(i)) => {
                    if let Err(e) = engine.stop(i, false) {
                        engine.fail(NAMES[i], e);
                    }
                }
                Ok(Command::Save(settings)) => {
                    let result = (|| -> Result<()> {
                        settings.validate()?;
                        // Shutdown must always use the settings that launched each owned server.
                        anyhow::ensure!(
                            self_has_no_owned_database_changes(&engine, &settings),
                            "Stop owned databases before changing their settings"
                        );
                        platform::set_autostart(settings.sign_in)?;
                        settings.save()
                    })();
                    match result {
                        Ok(()) => {
                            engine.config = (*settings).clone();
                            let _ = engine.events.send(Event::Saved(settings));
                            engine.log("Settings saved.");
                        }
                        Err(e) => {
                            let _ = engine.events.send(Event::SaveFailed(format!("{e:#}")));
                            engine.fail("Save settings", e);
                        }
                    }
                }
                Ok(Command::CheckUpdate) => engine.check_update(),
                Ok(Command::InstallUpdate) => {
                    if engine.install_update() {
                        let _ = engine.events.send(Event::Exit);
                        break;
                    }
                }
                Ok(Command::Quit(force)) => {
                    startup_at = None;
                    if engine.shutdown(force) {
                        let _ = engine.events.send(Event::Exit);
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    engine.shutdown(false);
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
            if startup_at.is_some_and(|deadline| Instant::now() >= deadline) {
                startup_at = None;
                let enabled = resume_set.take().unwrap_or(engine.config.startup);
                for (i, on) in enabled.into_iter().enumerate() {
                    if on {
                        engine.start(i);
                    }
                }
            }
            for i in [0, 1, 3] {
                let result = engine.children[i]
                    .as_mut()
                    .and_then(|child| child.try_wait().ok().flatten());
                if let Some(code) = result {
                    engine.children[i] = None;
                    engine.status[i] = "Exited".into();
                    engine.fail(
                        NAMES[i],
                        anyhow::anyhow!("Process exited unexpectedly ({code})."),
                    );
                }
            }
            if Instant::now() >= next_check {
                if engine.config.auto_update && !engine.config.repository.is_empty() {
                    engine.check_update();
                    if engine.update.is_some() && engine.install_update() {
                        let _ = engine.events.send(Event::Exit);
                        break;
                    }
                }
                next_check = Instant::now() + Duration::from_secs(6 * 3600);
            }
            engine.publish();
        }
    });
    (tx, rx)
}

impl Engine {
    fn log(&mut self, message: &str) {
        let line = format!(
            "{}  {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            message
        );
        if let Some(file) = self.log.as_mut() {
            // Rotate during long-running sessions as well as on launch.
            if file
                .metadata()
                .map(|m| m.len() > 2_000_000)
                .unwrap_or(false)
            {
                self.log = None;
                if let Ok(dir) = config::data_dir() {
                    let _ = fs::remove_file(dir.join("app.previous.log"));
                    let _ = fs::rename(dir.join("app.log"), dir.join("app.previous.log"));
                    self.log = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(dir.join("app.log"))
                        .ok();
                }
            }
        }
        if let Some(file) = self.log.as_mut() {
            let _ = writeln!(file, "{line}");
        }
        let _ = self.events.send(Event::Log(line));
    }
    fn fail(&mut self, label: &str, error: anyhow::Error) {
        let message = format!("{label}: {error:#}");
        self.log(&message);
        platform::notify(message);
    }
    fn database(&self, i: usize) -> &Database {
        if i == 0 {
            &self.config.mysql
        } else {
            &self.config.maria
        }
    }
    fn start(&mut self, i: usize) {
        if i > 3 || self.children[i].is_some() {
            return;
        }
        self.log(&format!("Starting {}...", NAMES[i]));
        let result = match i {
            0 | 1 => self.start_database(i),
            2 => self.login(),
            3 => self.start_helper(),
            _ => unreachable!(),
        };
        if let Err(e) = result {
            // A timed-out start keeps its process managed; leave "Started; readiness timed out"
            // so the UI still offers Stop instead of stranding it.
            if self.children[i].is_none() {
                self.status[i] = "Failed".into();
            }
            self.fail(NAMES[i], e);
        }
        self.publish();
    }
    fn publish(&mut self) {
        let now = chrono::Local::now().format("%H:%M").to_string();
        stamp_since(&self.status, &mut self.since, &now);
        let _ = self
            .events
            .send(Event::Status(self.status.clone(), self.since.clone()));
    }
    fn start_database(&mut self, i: usize) -> Result<()> {
        let db = self.database(i).clone();
        let address: SocketAddr = format!("127.0.0.1:{}", db.port).parse()?;
        if TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok() {
            self.status[i] = "Port already in use (not managed)".into();
            self.log(&format!(
                "{} port is already in use; no process started or adopted.",
                NAMES[i]
            ));
            return Ok(());
        }
        anyhow::ensure!(
            std::path::Path::new(&db.executable).is_file(),
            "Server executable not found. Configure its path in Settings."
        );
        anyhow::ensure!(
            std::path::Path::new(&db.defaults_file).is_file(),
            "Database configuration file not found."
        );
        let dir = config::data_dir()?;
        fs::create_dir_all(&dir)?;
        let log_path = dir.join(format!("{}.console.log", NAMES[i].to_lowercase()));
        // Database error logs belong to the database; capture startup console errors separately.
        let output = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)?;
        let mut command = platform::hidden(&db.executable);
        command
            .arg(format!("--defaults-file={}", db.defaults_file))
            .arg(format!("--port={}", db.port));
        // MySQL 8 on Windows otherwise runs a monitor process that spawns the real server, so the
        // PID we hold never owns the port: readiness, graceful stop and force quit all miss it.
        // MariaDB has no monitor and rejects the flag.
        let version = platform::hidden(&db.executable).arg("--version").output()?;
        if !String::from_utf8_lossy(&version.stdout).contains("MariaDB") {
            command.arg("--no-monitor");
        }
        let child = command
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output)
            .spawn()
            .context("Could not launch database")?;
        self.children[i] = Some(child);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(code) = self.children[i].as_mut().unwrap().try_wait()? {
                self.children[i] = None;
                anyhow::bail!("Database exited ({code}); inspect {}", log_path.display());
            }
            if TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok()
                && owns_listener(self.children[i].as_ref().unwrap().id(), &db.port)?
            {
                break;
            }
            if Instant::now() >= deadline {
                self.status[i] = "Started; readiness timed out".into();
                anyhow::bail!("Process started but port {} did not become ready. It remains managed; inspect {}", db.port, log_path.display());
            }
            thread::sleep(Duration::from_millis(250));
        }
        self.status[i] = format!("Running (PID {})", self.children[i].as_ref().unwrap().id());
        self.log(&format!("{} is accepting connections.", NAMES[i]));
        Ok(())
    }
    fn login(&mut self) -> Result<()> {
        let user = std::env::var("PORTAL_USER")
            .context("Set the PORTAL_USER user environment variable and restart the app")?;
        let password = std::env::var("PORTAL_PASS")
            .context("Set the PORTAL_PASS user environment variable and restart the app")?;
        anyhow::ensure!(
            !user.is_empty() && !password.is_empty(),
            "Portal credentials cannot be empty"
        );
        let base = url::Url::parse(&self.config.portal_url)?;
        let login_url = base.join("/login.xml")?;
        let referer = base.join("/httpclient.html")?;
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .danger_accept_invalid_certs(self.config.portal_skip_tls_validation)
            .build()?;
        let epoch = chrono::Utc::now().timestamp_millis().to_string();
        let response = client
            .post(login_url)
            .header("Referer", referer.as_str())
            .form(&[
                ("mode", "191"),
                ("username", user.as_str()),
                ("password", password.as_str()),
                ("a", epoch.as_str()),
                ("producttype", "0"),
            ])
            .send()
            .context("Portal request failed")?
            .error_for_status()
            .context("Portal returned an HTTP error")?;
        let body = response.text()?;
        let reply = parse_portal(&body)?;
        // Only status is logged; server messages could echo submitted credentials.
        anyhow::ensure!(
            reply.login_succeeded(),
            "Portal rejected login (status {}).",
            safe_status(&reply.status)
        );
        if reply.status.trim().eq_ignore_ascii_case("LIVE") {
            self.status[2] = "Logged in (portal returned LIVE)".into();
            self.log("Sophos accepted the session (LIVE). No heartbeat is enabled.");
        } else {
            self.status[2] = "Logged in (one-time request)".into();
            self.log("Sophos login succeeded. No heartbeat is enabled.");
        }
        Ok(())
    }
    fn start_helper(&mut self) -> Result<()> {
        let path = config::data_dir()?.join("db.ps1");
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, include_bytes!("../assets/db.ps1"))?;
        let version = platform::hidden(&self.config.pwsh)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$PSVersionTable.PSVersion.Major",
            ])
            .output()
            .context("PowerShell 7 was not found; see installation instructions")?;
        anyhow::ensure!(
            version.status.success()
                && String::from_utf8_lossy(&version.stdout)
                    .trim()
                    .parse::<u32>()
                    .unwrap_or(0)
                    >= 7,
            "PowerShell 7 or newer is required"
        );
        let child = platform::hidden(&self.config.pwsh)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.status[3] = format!("Running (PID {})", child.id());
        self.children[3] = Some(child);
        self.log("Started the unchanged PowerShell helper, hidden.");
        Ok(())
    }
    fn stop(&mut self, i: usize, force: bool) -> Result<()> {
        let Some(child) = self.children[i].as_mut() else {
            return Ok(());
        };
        if child.try_wait()?.is_some() {
            self.children[i] = None;
            self.status[i] = "Stopped".into();
            return Ok(());
        }
        if i == 3 || force {
            child.kill()?;
            child.wait()?;
        } else {
            let db = self.database(i).clone();
            anyhow::ensure!(owns_listener(self.children[i].as_ref().unwrap().id(), &db.port)?,
                "Configured port is not owned by this app's database process. Refusing to send shutdown to another process.");
            let mut command = platform::hidden(&db.admin_executable);
            command
                .args(["--no-defaults", "--protocol=tcp", "--host=127.0.0.1"])
                .arg(format!("--port={}", db.port))
                .arg(format!("--user={}", db.admin_user))
                .arg("--connect-timeout=5")
                .arg("shutdown")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // Avoid passwords on the command line or in logs. A blank env name means no password.
            command.env_remove("MYSQL_PWD");
            if !db.password_env.is_empty() {
                if let Ok(password) = std::env::var(&db.password_env) {
                    command.env("MYSQL_PWD", password);
                }
            }
            let mut admin = command
                .spawn()
                .context("Could not run mysqladmin for graceful shutdown")?;
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                if self.children[i].as_mut().unwrap().try_wait()?.is_some() {
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = admin.kill();
                    let _ = admin.wait();
                    anyhow::bail!("Graceful shutdown timed out. Check the admin executable, username, and password environment variable in Settings. The database has NOT been force-stopped.");
                }
                thread::sleep(Duration::from_millis(200));
            }
            let _ = admin.kill();
            let _ = admin.wait();
        }
        self.children[i] = None;
        self.status[i] = "Stopped".into();
        self.log(&format!("Stopped {} (owned by this app).", NAMES[i]));
        Ok(())
    }
    fn shutdown(&mut self, force: bool) -> bool {
        let mut okay = true;
        for i in [3, 1, 0] {
            if let Err(e) = self.stop(i, force) {
                okay = false;
                self.fail(NAMES[i], e);
            }
        }
        // Sophos login is a completed request; quitting does not log out the network session.
        if okay {
            self.log("All app-owned processes stopped.");
        } else {
            self.log("Quit/update postponed. Correct shutdown settings and retry, or explicitly Force quit.");
        }
        okay
    }
    fn check_update(&mut self) {
        let _ = self
            .events
            .send(Event::Update("Checking GitHub Releases...".into(), false));
        match updater::check(&self.config.repository) {
            Ok(Some(update)) => {
                let text = format!("Version {} is available", update.version);
                self.log(&text);
                self.update = Some(update);
                let _ = self.events.send(Event::Update(text, true));
            }
            Ok(None) => {
                let _ = self
                    .events
                    .send(Event::Update("You have the latest release.".into(), false));
            }
            Err(e) => {
                self.log(&format!("Update check: {e:#}"));
                let _ = self
                    .events
                    .send(Event::Update(format!("Update unavailable: {e:#}"), false));
            }
        }
    }
    fn install_update(&mut self) -> bool {
        let Some(update) = self.update.as_ref() else {
            self.log("Check for an update before installing.");
            return false;
        };
        let installer = match updater::download(update) {
            Ok(path) => path,
            Err(e) => {
                self.fail("Download update", e);
                return false;
            }
        };
        let running = std::array::from_fn::<_, 4, _>(|i| {
            self.children[i].is_some() || (i == 2 && self.status[2].starts_with("Logged in"))
        });
        if !self.shutdown(false) {
            return false;
        }
        let result = (|| -> Result<()> {
            let resume = config::data_dir()?.join("resume.json");
            fs::write(resume, serde_json::to_vec(&running)?)?;
            platform::launch_installer(&installer)?;
            Ok(())
        })();
        match result {
            Ok(()) => true,
            Err(e) => {
                self.fail("Install update", e);
                // Restore the prior work if the installer could not even be launched.
                for (i, on) in running.into_iter().enumerate() {
                    if on {
                        self.start(i);
                    }
                }
                false
            }
        }
    }
}

fn self_has_no_owned_database_changes(engine: &Engine, settings: &Config) -> bool {
    (0..2).all(|i| {
        let old = engine.database(i);
        let new = if i == 0 {
            &settings.mysql
        } else {
            &settings.maria
        };
        // Permit fixing shutdown credentials while a server is running, but never
        // retarget a running server's identity or shutdown port.
        engine.children[i].is_none()
            || (old.executable == new.executable
                && old.defaults_file == new.defaults_file
                && old.port == new.port)
    })
}

fn owns_listener(pid: u32, port: &str) -> Result<bool> {
    let output = platform::hidden("netstat.exe")
        .args(["-ano", "-p", "tcp"])
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "Could not inspect TCP listener ownership"
    );
    Ok(String::from_utf8_lossy(&output.stdout).lines().any(|line| {
        let parts: Vec<_> = line.split_whitespace().collect();
        parts.len() >= 5
            && parts[0] == "TCP"
            && parts[1].ends_with(&format!(":{port}"))
            && parts[3] == "LISTENING"
            && parts[4].parse::<u32>().ok() == Some(pid)
    }))
}

#[derive(Deserialize)]
pub struct PortalReply {
    pub status: String,
}
impl PortalReply {
    fn login_succeeded(&self) -> bool {
        let status = self.status.trim();
        status.eq_ignore_ascii_case("LOGIN") || status.eq_ignore_ascii_case("LIVE")
    }
}
pub fn parse_portal(body: &str) -> Result<PortalReply> {
    quick_xml::de::from_str(body).context("Portal returned an unreadable XML response")
}
fn safe_status(status: &str) -> String {
    status
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(40)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn login_accepts_live_and_login_but_not_rejection_or_logout() {
        for status in ["LOGIN", "LIVE", " live ", "login"] {
            let xml =
                format!("<requestresponse><status><![CDATA[{status}]]></status></requestresponse>");
            assert!(parse_portal(&xml).unwrap().login_succeeded());
        }
        for status in ["FAIL", "LOGOUT", "LOGIN_FAILED", "LIVE_FAILED", ""] {
            assert!(!PortalReply {
                status: status.into()
            }
            .login_succeeded());
        }
    }
    #[test]
    fn since_stamps_once_and_clears_on_stop() {
        let mut status: [String; 4] = std::array::from_fn(|_| "Stopped".into());
        let mut since: [Option<String>; 4] = Default::default();
        status[0] = "Running (PID 1)".into();
        stamp_since(&status, &mut since, "09:13");
        stamp_since(&status, &mut since, "09:20");
        assert_eq!(since[0].as_deref(), Some("09:13"));
        assert_eq!(since[1], None);
        status[0] = "Exited".into();
        stamp_since(&status, &mut since, "09:30");
        assert_eq!(since[0], None);
    }

    #[test]
    fn portal_status_handles_cdata_and_rejection() {
        assert_eq!(parse_portal("<requestresponse><status><![CDATA[LOGIN]]></status><message>ok</message></requestresponse>").unwrap().status, "LOGIN");
        assert_eq!(
            parse_portal("<requestresponse><status>FAIL</status></requestresponse>")
                .unwrap()
                .status,
            "FAIL"
        );
        assert!(parse_portal("not xml").is_err());
    }
}
