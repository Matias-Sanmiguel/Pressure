use std::path::Path;

pub fn register_context_menu(exe_path: &Path) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use winreg::{RegKey, enums::*};
        let extensions = [
            ".mp4", ".mkv", ".mov", ".avi", ".webm", ".flv",
            ".wmv", ".m4v", ".ts", ".mpg", ".mpeg", ".m2ts",
        ];
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for ext in &extensions {
            let shell_path = format!("Software\\Classes\\{}\\shell\\pressure", ext);
            let cmd_path = format!("{}\\command", shell_path);
            let (label_key, _) = hkcu.create_subkey(&shell_path)?;
            label_key.set_value("", &"Comprimir con PRESSURE")?;
            label_key.set_value("Icon", &exe_path.to_string_lossy().as_ref())?;
            let (cmd_key, _) = hkcu.create_subkey(&cmd_path)?;
            let cmd = format!("\"{}\" \"%1\"", exe_path.display());
            cmd_key.set_value("", &cmd)?;
        }
        return Ok(());
    }
    let _ = exe_path;
    anyhow::bail!("context menu solo disponible en Windows")
}

pub fn unregister_context_menu() -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use winreg::{RegKey, enums::*};
        let extensions = [
            ".mp4", ".mkv", ".mov", ".avi", ".webm", ".flv",
            ".wmv", ".m4v", ".ts", ".mpg", ".mpeg", ".m2ts",
        ];
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for ext in &extensions {
            let shell_path = format!("Software\\Classes\\{}\\shell\\pressure", ext);
            hkcu.delete_subkey_all(&shell_path).ok();
        }
        return Ok(());
    }
    anyhow::bail!("context menu solo disponible en Windows")
}

pub fn send_notification(title: &str, body: &str) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .show()
            .ok();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (title, body);
    }
}

pub fn open_folder(path: &Path) {
    #[cfg(target_os = "windows")]
    { let _ = std::process::Command::new("explorer").arg(path).spawn(); }
    #[cfg(target_os = "macos")]
    { let _ = std::process::Command::new("open").arg(path).spawn(); }
    #[cfg(target_os = "linux")]
    { let _ = std::process::Command::new("xdg-open").arg(path).spawn(); }
}
