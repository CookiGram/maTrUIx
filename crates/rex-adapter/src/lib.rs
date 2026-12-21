//! Tout ce qui est propre au terminal Rex. Le moteur n'en dépend pas.
//!
//! Un onglet de salon ou de fil est une fenêtre Rex nommée d'après l'adresse
//! de la cible. « Ouvrir » sélectionne la fenêtre si elle existe déjà, sinon
//! la crée : jamais deux onglets pour la même cible.
//!
//! La CLI Rex est appelée par `$REX_BIN_DIR/rex`, jamais par le `PATH` :
//! sur certains postes, un autre programme nommé `rex` (l'outil de
//! déploiement Perl de Homebrew) la masque.

use std::fmt;
use std::path::PathBuf;
use std::process::Command;

use engine::Target;

pub mod resume;
pub mod status;

/// Préfixe des fenêtres Rex ouvertes par le client.
pub const LABEL_PREFIX: &str = "mx:";

/// Nom de la fenêtre Rex d'une cible.
pub fn window_label(target: &Target) -> String {
    format!("{LABEL_PREFIX}{}", target.to_address())
}

/// Cible correspondant à un nom de fenêtre, si la fenêtre a été ouverte par le client.
pub fn target_from_label(label: &str) -> Option<Target> {
    Target::parse(label.strip_prefix(LABEL_PREFIX)?).ok()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Opened {
    Created,
    Focused,
    /// Déjà ouvert, laissé en arrière-plan (ouverture sans bascule).
    AlreadyOpen,
}

#[derive(Debug)]
pub enum RexError {
    /// Pas dans un onglet Rex (`REX_BIN_DIR` absent).
    NotInRex,
    Command(String),
    Output(String),
}

impl fmt::Display for RexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RexError::NotInRex => f.write_str("pas dans Rex : REX_BIN_DIR n'est pas défini"),
            RexError::Command(e) => write!(f, "commande rex en échec : {e}"),
            RexError::Output(e) => write!(f, "réponse rex illisible : {e}"),
        }
    }
}

impl std::error::Error for RexError {}

/// Chemin de la CLI du terminal Rex.
pub fn rex_bin() -> Result<PathBuf, RexError> {
    if let Some(dir) = std::env::var_os("REX_BIN_DIR") {
        return Ok(PathBuf::from(dir).join("rex"));
    }
    // Hors d'une fenêtre Rex (clic sur une alerte) : la CLI livrée avec
    // l'application ; elle vise alors la session affichée par Rex.
    let installed = std::env::var_os("HOME").map(|home| {
        PathBuf::from(home).join(
            "Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex",
        )
    });
    installed
        .filter(|path| path.is_file())
        .ok_or(RexError::NotInRex)
}

/// Noms des fenêtres de la session courante, à partir de `rex window ls --json`.
pub fn window_labels(json: &str) -> Result<Vec<String>, RexError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| RexError::Output(e.to_string()))?;
    let windows = value
        .get("windows")
        .and_then(|w| w.as_array())
        .ok_or_else(|| RexError::Output("champ « windows » absent".into()))?;
    Ok(windows
        .iter()
        .filter_map(|w| w.get("label").and_then(|l| l.as_str()).map(str::to_owned))
        .collect())
}

fn run(args: &[&str]) -> Result<String, RexError> {
    let output = Command::new(rex_bin()?)
        .args(args)
        .output()
        .map_err(|e| RexError::Command(e.to_string()))?;
    if !output.status.success() {
        return Err(RexError::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Ouvre la cible dans un onglet Rex : sélectionne la fenêtre existante,
/// ou en crée une qui lance `command` (le client, positionné sur la cible).
/// Nom de la fenêtre principale quand c'est un onglet qui l'a créée.
pub const MAIN_LABEL: &str = "mx:main";

/// Revient à la fenêtre principale : le bloc qu'elle a déclaré (`main_block`),
/// sinon une fenêtre `mx:main`, créée avec `command` si besoin.
pub fn open_main(main_block: Option<&str>, command: &[String]) -> Result<Opened, RexError> {
    if let Some(block) = main_block
        && run(&["focus", block]).is_ok()
    {
        return Ok(Opened::Focused);
    }
    let listing = run(&["window", "ls", "--json"])?;
    if let Some(window) = window_id(&listing, MAIN_LABEL)? {
        focus_window(&listing, &window)?;
        return Ok(Opened::Focused);
    }
    let mut args: Vec<&str> = vec!["window", "new", MAIN_LABEL, "--"];
    args.extend(command.iter().map(String::as_str));
    run(&args)?;
    Ok(Opened::Created)
}

/// Ouvre la cible dans son onglet Rex, ou retrouve l'onglet existant. Avec
/// `switch`, l'onglet passe au premier plan ; sinon, on reste où l'on est.
pub fn open(target: &Target, command: &[String], switch: bool) -> Result<Opened, RexError> {
    let label = window_label(target);
    let listing = run(&["window", "ls", "--json"])?;
    if let Some(window) = window_id(&listing, &label)? {
        if !switch {
            return Ok(Opened::AlreadyOpen);
        }
        focus_window(&listing, &window)?;
        return Ok(Opened::Focused);
    }
    let focus = if switch {
        "--focus=true"
    } else {
        "--focus=false"
    };
    let mut args: Vec<&str> = vec!["window", "new", &label, focus, "--"];
    args.extend(command.iter().map(String::as_str));
    run(&args)?;
    if switch {
        // Rex ne bascule pas toujours de lui-même vers la fenêtre créée :
        // on la rend active par l'API, dans la session de l'appelant.
        let listing = run(&["window", "ls", "--json"])?;
        if let Some(window) = window_id(&listing, &label)? {
            focus_window(&listing, &window)?;
        }
    }
    Ok(Opened::Created)
}

/// Identifiant de la fenêtre portant ce nom, dans la liste `window ls --json`.
fn window_id(json: &str, label: &str) -> Result<Option<String>, RexError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| RexError::Output(e.to_string()))?;
    Ok(value
        .get("windows")
        .and_then(|w| w.as_array())
        .into_iter()
        .flatten()
        .find(|w| w.get("label").and_then(|l| l.as_str()) == Some(label))
        .and_then(|w| w.get("window_id").and_then(|i| i.as_str()))
        .map(str::to_owned))
}

/// Rend une fenêtre active (`session.focus_window`), dans la session de la liste.
fn focus_window(listing: &str, window: &str) -> Result<(), RexError> {
    let value: serde_json::Value =
        serde_json::from_str(listing).map_err(|e| RexError::Output(e.to_string()))?;
    let session = value
        .get("session_id")
        .and_then(|s| s.as_str())
        .ok_or_else(|| RexError::Output("champ « session_id » absent".into()))?;
    let input = serde_json::json!({ "session_id": session, "window_id": window }).to_string();
    run(&["api", "call", "session.focus_window", &input])?;
    show_in_apps(session, window);
    Ok(())
}

/// L'application Rex garde son propre onglet affiché : on lui demande de
/// montrer cette fenêtre (action « Aller à la session », `session.select`),
/// pour chaque application connectée qui affiche cette session.
fn show_in_apps(session: &str, window: &str) {
    let Ok(listing) = run(&["api", "call", "client.list"]) else {
        return;
    };
    for client in app_clients(&listing, session) {
        let input = serde_json::json!({
            "client_id": client,
            "action": "session.select",
            "args": { "session_id": session, "window_id": window },
            "origin": "api",
        })
        .to_string();
        let _ = run(&["api", "call", "client.perform", &input]);
    }
}

/// Applications Rex (pas la ligne de commande) qui affichent cette session.
fn app_clients(json: &str, session: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    value
        .get("clients")
        .and_then(|c| c.as_array())
        .into_iter()
        .flatten()
        .filter(|c| c.pointer("/info/kind").and_then(|k| k.as_str()) == Some("app"))
        .filter(|c| {
            c.get("session_ids")
                .and_then(|s| s.as_array())
                .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(session)))
        })
        .filter_map(|c| {
            c.get("client_id")
                .and_then(|i| i.as_str())
                .map(str::to_owned)
        })
        .collect()
}

/// Ouvre une adresse dans le navigateur : par `rex open` (navigateur de la
/// machine où tourne Rex, même à distance) ; si Rex refuse (option « Remote
/// Control » désactivée) ou hors de Rex, avec `open` de macOS.
pub fn open_url(url: &str) -> Result<(), RexError> {
    // Pages Web : par Rex (navigateur de la machine où tourne l'application
    // Rex). Autres adresses (element://…) : application de ce Mac, par macOS.
    let web = url.starts_with("https://") || url.starts_with("http://");
    if web
        && let Ok(rex) = rex_bin()
        && Command::new(rex)
            .arg("open")
            .arg(url)
            .output()
            .is_ok_and(|o| o.status.success())
    {
        return Ok(());
    }
    let output = Command::new("/usr/bin/open")
        .arg(url)
        .output()
        .map_err(|e| RexError::Command(e.to_string()))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(RexError::Output(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{EventId, RoomId};

    #[test]
    fn nom_de_fenetre_aller_retour() {
        let fil = Target::Thread(RoomId("!a:x".into()), EventId("$q".into()));
        let label = window_label(&fil);
        assert_eq!(label, "mx:room/!a:x/thread/$q");
        assert_eq!(target_from_label(&label), Some(fil));
        assert_eq!(target_from_label("Window c2342e59"), None);
    }

    #[test]
    fn lecture_de_la_liste_des_fenetres() {
        // Forme observée de `rex window ls --json` (champs inutiles retirés).
        let json = r#"{"session_id":"session:1","label":"silent-alcove","windows":[
            {"window_id":"window:1","label":"Window c2342e59"},
            {"window_id":"window:2","label":"mx:room/!a:x"}]}"#;
        assert_eq!(
            window_labels(json).unwrap(),
            vec!["Window c2342e59".to_owned(), "mx:room/!a:x".to_owned()]
        );
        assert!(window_labels("{}").is_err());
        assert!(window_labels("pas du json").is_err());
    }

    #[test]
    fn applications_qui_affichent_la_session() {
        let json = r#"{"clients": [
            {"client_id": "client:app", "info": {"kind": "app"}, "session_ids": ["session:a", "session:b"]},
            {"client_id": "client:cli", "info": {"kind": "cli"}, "session_ids": ["session:a"]},
            {"client_id": "client:autre", "info": {"kind": "app"}, "session_ids": ["session:c"]}
        ]}"#;
        assert_eq!(
            super::app_clients(json, "session:a"),
            vec!["client:app".to_owned()]
        );
        assert!(super::app_clients("pas du json", "session:a").is_empty());
    }
}
