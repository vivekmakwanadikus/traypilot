use anyhow::{Context, Result};
use std::{os::windows::process::CommandExt, process::Command};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS},
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
};

pub fn hidden(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    command
}

pub fn notify(message: impl Into<String>) {
    let message = message.into();
    std::thread::spawn(move || notify_blocking(&message));
}

pub fn notify_blocking(message: &str) {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide("TrayPilot").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// True when Windows apps are set to dark mode. Defaults to light if the value is missing.
pub fn system_dark() -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .is_ok_and(|light| light == 0)
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")?;
    if enabled {
        let exe = std::env::current_exe()?;
        key.set_value("TrayPilot", &format!("\"{}\" --tray", exe.display()))?;
    } else {
        match key.delete_value("TrayPilot") {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    // Replace the pre-rename startup entry after the current entry is configured.
    match key.delete_value("powershell-rust") {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

pub struct Instance(*mut std::ffi::c_void);
impl Instance {
    pub fn acquire() -> Result<Self> {
        let name: Vec<_> = "Local\\powershell-rust-0.1"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        anyhow::ensure!(!handle.is_null(), "Could not create single-instance guard");
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                CloseHandle(handle);
            }
            anyhow::bail!("TrayPilot is already running. Open it from its tray icon.");
        }
        Ok(Self(handle))
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub fn launch_installer(path: &std::path::Path) -> Result<()> {
    hidden(path)
        .args(["/S", "/UPDATE"])
        .spawn()
        .context("Could not start update installer")?;
    Ok(())
}
