//! Alertes macOS (centre de notifications), affichées pour le moteur.
//!
//! Avec l'application d'alertes installée (`scripts/install.sh`), l'alerte est
//! à son nom et un clic ouvre la cible dans Rex. Sinon, repli sur osascript
//! (pas d'action au clic). Le texte est passé en argument, jamais inséré dans
//! un script ; le texte des messages n'y figure jamais (seulement qui écrit et
//! dans quel salon).

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Programme de l'application d'alertes installée.
fn notifier() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let path = PathBuf::from(home).join("Applications/maTrUIx.app/Contents/MacOS/maTrUIx");
    path.is_file().then_some(path)
}

pub fn show(title: &str, text: &str, address: &str) {
    let child = match notifier() {
        Some(app) => Command::new(app)
            .args(["post", title, text, address])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn(),
        None => Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                title,
                text,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn(),
    };
    // Attendu à part, pour ne pas laisser de processus zombie.
    if let Ok(mut child) = child {
        std::thread::spawn(move || child.wait());
    }
}
