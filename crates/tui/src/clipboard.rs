//! Image du presse-papiers macOS (capture d'écran copiée), enregistrée en
//! PNG dans le cache privé pour être envoyée.

use std::path::PathBuf;
use std::process::Command;

const SCRIPT: &str = r#"on run argv
  set png to the clipboard as «class PNGf»
  set f to open for access (POSIX file (item 1 of argv)) with write permission
  set eof f to 0
  write png to f
  close access f
end run"#;

/// Met un texte dans le presse-papiers (pbcopy, texte par l'entrée standard).
pub fn copy_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new("/usr/bin/pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .ok_or("pbcopy sans entrée")?
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

/// Enregistre l'image du presse-papiers ; renvoie son chemin.
pub fn save_image() -> Result<String, String> {
    let home = std::env::var_os("HOME").ok_or("HOME absent")?;
    let dir = PathBuf::from(home).join("Library/Caches/matrix-terminal-client/outbox");
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| e.to_string())?;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("capture-{stamp}.png"));
    let status = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .arg(&path)
        .output()
        .map_err(|e| e.to_string())?;
    if !status.status.success() {
        return Err("Pas d'image dans le presse-papiers : tape ou glisse un fichier.".into());
    }
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path.to_string_lossy().into_owned())
}
