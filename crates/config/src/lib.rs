//! Configuration locale du client : un fichier TOML écrit par l'assistant de
//! première connexion, puis relu à chaque lancement.
//!
//! Emplacement : `$MX_CONFIG`, sinon `~/.config/matrix-terminal-client/config.toml`
//! (dossier 0700, fichier 0600). Aucun secret n'y est écrit : la session Matrix
//! ira dans le Trousseau macOS.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Page publique du client, demandée par MAS à l'enregistrement d'un client.
pub const DEFAULT_PUBLIC_PAGE: &str = "https://github.com/CookiGram/maTrUIx";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub server: Server,
    pub client: Client,
    /// Compte connecté, après la connexion SSO. La session elle-même (jetons)
    /// est dans le Trousseau, jamais ici.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    /// Préférences d'affichage.
    #[serde(default)]
    pub display: Display,
    /// Application d'appel Web du serveur (salles vidéo, appels).
    #[serde(default, skip_serializing_if = "Call::is_empty")]
    pub call: Call,
}

/// Application d'appel ouverte dans le navigateur. `url` contient `{room}`,
/// remplacé par l'identifiant du salon, par exemple
/// `https://element.exemple.org/#/room/{room}` (Element Web du serveur) ou
/// `https://call.exemple.org/room/#/?roomId={room}` (Element Call).
/// Vide : aucune application (aucun service tiers par défaut).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
}

impl Call {
    pub fn is_empty(&self) -> bool {
        self.url.is_empty()
    }

    /// Adresse à ouvrir pour ce salon, si une application est réglée.
    pub fn link(&self, room: &str) -> Option<String> {
        let url = self.url.trim();
        if url.is_empty() || !url.contains("{room}") {
            return None;
        }
        let encoded: String = room
            .bytes()
            .map(|b| match b {
                // `!` et `:` sont permis dans une ancre ou une requête, et Element
                // les attend tels quels dans `#/room/!id:serveur`.
                b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'-'
                | b'.'
                | b'_'
                | b'~'
                | b'!'
                | b':' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect();
        Some(url.replace("{room}", &encoded))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    /// Ordre des conversations : `"activite"` (dernière active en haut) ou
    /// `"alphabetique"`.
    #[serde(default)]
    pub room_order: RoomOrder,
    /// Palette de couleurs (`"bleu-nuit"`, `"catppuccin"`, `"tokyo-night"`,
    /// `"nord"`, `"gruvbox"`, `"dracula"`) ; vide : la palette par défaut.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub theme: String,
    /// Style de la conversation : `"cartes"`, `"bulles"` ou `"flux"` ;
    /// vide : les cartes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoomOrder {
    #[default]
    #[serde(rename = "activite")]
    Activity,
    #[serde(rename = "alphabetique")]
    Alphabetical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Identifiant Matrix (`@nom:serveur`).
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    /// Ce qui a été saisi : nom du serveur (`exemple.org`) ou adresse.
    pub name: String,
    /// Adresse du homeserver, trouvée par la découverte (`.well-known`).
    pub homeserver: String,
    /// Émetteur OAuth 2.0 (MAS) : la connexion passe par lui, dans le navigateur.
    pub issuer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    /// Page HTTPS publique qui présente le client (exigée par MAS).
    pub public_page: String,
}

#[derive(Debug)]
pub enum Error {
    NoHome,
    Io(PathBuf, std::io::Error),
    Parse(PathBuf, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoHome => write!(f, "dossier personnel introuvable (HOME)"),
            Error::Io(p, e) => write!(f, "{} : {e}", p.display()),
            Error::Parse(p, e) => write!(f, "{} illisible : {e}", p.display()),
        }
    }
}

impl std::error::Error for Error {}

pub fn path() -> Result<PathBuf, Error> {
    if let Some(p) = std::env::var_os("MX_CONFIG").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or(Error::NoHome)?;
    Ok(PathBuf::from(home).join(".config/matrix-terminal-client/config.toml"))
}

/// Lit la configuration ; `None` si le fichier n'existe pas encore.
pub fn load(path: &Path) -> Result<Option<Config>, Error> {
    match fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)
            .map(Some)
            .map_err(|e| Error::Parse(path.to_owned(), e.message().to_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Io(path.to_owned(), e)),
    }
}

/// Écrit la configuration (fichier temporaire puis renommage), lisible par
/// l'utilisateur seul.
pub fn save(path: &Path, config: &Config) -> Result<(), Error> {
    let io = |e| Error::Io(path.to_owned(), e);
    if let Some(dir) = path.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(io)?;
    }
    let body =
        toml::to_string_pretty(config).map_err(|e| Error::Parse(path.to_owned(), e.to_string()))?;
    let text = format!(
        "# Configuration du client Matrix pour Rex, écrite par l'assistant de première connexion.\n\
         # Supprimer ce fichier relance l'assistant. Aucun secret ici : la session va dans le Trousseau.\n\n{body}"
    );
    let tmp = path.with_extension("toml.tmp");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(io)?;
    file.write_all(text.as_bytes()).map_err(io)?;
    file.sync_all().map_err(io)?;
    fs::rename(&tmp, path).map_err(io)
}

#[cfg(test)]
mod call_tests {
    use super::Call;

    #[test]
    fn adresse_de_l_appel() {
        let call = Call {
            url: "https://call.exemple.org/room/#/?roomId={room}".into(),
        };
        assert_eq!(
            call.link("!abc:exemple.org").as_deref(),
            Some("https://call.exemple.org/room/#/?roomId=!abc:exemple.org")
        );
        let element = Call {
            url: "element://vector/webapp/#/room/{room}".into(),
        };
        assert_eq!(
            element.link("!abc:exemple.org").as_deref(),
            Some("element://vector/webapp/#/room/!abc:exemple.org")
        );
        // Un caractère inattendu est encodé : il ne peut pas casser l'adresse.
        assert_eq!(
            element.link("!a#b:x").as_deref(),
            Some("element://vector/webapp/#/room/!a%23b:x")
        );
        assert_eq!(Call::default().link("!abc:exemple.org"), None);
        let sans = Call {
            url: "https://call.exemple.org/".into(),
        };
        assert_eq!(sans.link("!abc:exemple.org"), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecrire_puis_relire() {
        let dir = std::env::temp_dir().join(format!("mx-config-test-{}", std::process::id()));
        let path = dir.join("sous/config.toml");
        assert!(load(&path).unwrap().is_none());
        let config = Config {
            server: Server {
                name: "exemple.org".into(),
                homeserver: "https://matrix.exemple.org/".into(),
                issuer: "https://auth.exemple.org/".into(),
            },
            client: Client {
                public_page: DEFAULT_PUBLIC_PAGE.into(),
            },
            account: Some(Account {
                user: "@moi:exemple.org".into(),
            }),
            display: Display {
                room_order: RoomOrder::Alphabetical,
                theme: "nord".into(),
                style: "bulles".into(),
            },
            call: Call {
                url: "https://element.exemple.org/#/room/{room}".into(),
            },
        };
        save(&path, &config).unwrap();
        assert_eq!(load(&path).unwrap(), Some(config));
        let mode = fs::metadata(&path).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(mode.mode() & 0o777, 0o600);
        let _ = fs::remove_dir_all(dir);
    }
}
