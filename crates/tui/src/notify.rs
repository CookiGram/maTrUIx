//! Alertes macOS (centre de notifications), affichées pour le moteur.
//!
//! Le texte est passé en argument du script, jamais inséré dedans : rien ne
//! peut s'y interpréter comme du code. Le texte des messages n'y figure jamais
//! (seulement qui écrit et dans quel salon).

use std::process::{Command, Stdio};

pub fn show(title: &str, text: &str) {
    let child = Command::new("/usr/bin/osascript")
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
        .spawn();
    // Attendu à part, pour ne pas laisser de processus zombie.
    if let Ok(mut child) = child {
        std::thread::spawn(move || child.wait());
    }
}
