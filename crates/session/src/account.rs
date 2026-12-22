//! Découverte du serveur, connexion SSO et secrets du Trousseau.

use super::*;

/// Nom des entrées du Trousseau.
pub(crate) const KEYCHAIN_SERVICE: &str = "matrix-terminal-client";

/// Nom du client tel que MAS l'affiche à la connexion.
pub(crate) const CLIENT_NAME: &str = "maTrUIx";

/// Ce que la découverte a trouvé sur le serveur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    /// Adresse du homeserver (après `.well-known`).
    pub homeserver: String,
    /// Émetteur OAuth 2.0 (MAS), `None` si le serveur n'en annonce pas.
    pub issuer: Option<String>,
    /// Synchronisation simplifiée (sliding sync) annoncée par le serveur.
    pub sliding_sync: bool,
}

/// Interroge le serveur (lectures publiques seulement : `.well-known`,
/// `/versions`, métadonnées OAuth). Bloquant : à appeler hors du fil de
/// l'interface.
pub fn discover(server: &str) -> Result<Discovery, String> {
    runtime()?.block_on(async {
        let client = Client::builder()
            .server_name_or_homeserver_url(server.trim())
            .build()
            .await
            .map_err(|e| format!("serveur introuvable : {e}"))?;
        let issuer = client
            .oauth()
            .server_metadata()
            .await
            .ok()
            .map(|m| m.issuer.to_string());
        let sliding_sync = client
            .available_sliding_sync_versions()
            .await
            .iter()
            .any(|v| !matches!(v, Version::None));
        Ok(Discovery {
            homeserver: client.homeserver().to_string(),
            issuer,
            sliding_sync,
        })
    })
}

/// Connexion SSO : enregistre le client auprès de MAS, fait ouvrir la page
/// d'autorisation par `open`, attend le retour du navigateur, puis garde la
/// session dans le Trousseau. Repart d'une base locale neuve (nouvel appareil).
/// Renvoie l'identifiant Matrix du compte. Bloquant.
pub fn login(
    config: &Config,
    open: impl FnOnce(&str) -> Result<(), String>,
) -> Result<String, String> {
    runtime()?.block_on(async {
        let dir = store_dir()?;
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{} : {e}", dir.display()))?;
        }
        create_private_dir(&dir)?;
        // Phrase secrète de la base locale : gardée en mémoire pendant la
        // connexion, rangée dans le Trousseau seulement une fois connecté.
        let passphrase = random_secret()?;

        let client = Client::builder()
            .homeserver_url(&config.server.homeserver)
            .sqlite_store(&dir, Some(&passphrase))
            .handle_refresh_tokens()
            .with_encryption_settings(encryption_settings())
            .build()
            .await
            .map_err(|e| format!("serveur : {e}"))?;

        let (redirect, redirected) = LocalServerBuilder::new()
            .spawn()
            .await
            .map_err(|e| format!("serveur local de retour : {e}"))?;
        let page = config
            .client
            .public_page
            .parse()
            .map_err(|e| format!("page du client invalide : {e}"))?;
        let metadata = ClientMetadata {
            client_name: Some(Localized::new(CLIENT_NAME.to_owned(), [])),
            ..ClientMetadata::new(
                ApplicationType::Native,
                vec![OAuthGrantType::AuthorizationCode {
                    redirect_uris: vec![redirect.clone()],
                }],
                Localized::new(page, []),
            )
        };
        let metadata = Raw::new(&metadata).map_err(|e| e.to_string())?;
        let oauth = client.oauth();
        let auth = oauth
            .login(redirect, None, Some(metadata.into()), None)
            .build()
            .await
            .map_err(|e| format!("MAS : {e}"))?;
        open(auth.url.as_str())?;
        let query = redirected
            .await
            .ok_or_else(|| "le navigateur n'est pas revenu".to_owned())?;
        oauth
            .finish_login(UrlOrQuery::Query(query.0))
            .await
            .map_err(|e| format!("connexion refusée : {e}"))?;
        let session = oauth
            .full_session()
            .ok_or_else(|| "session absente après la connexion".to_owned())?;
        store_secret("store", &passphrase)?;
        save_session(&session)?;
        Ok(session.user.meta.user_id.to_string())
    })
}

/// Base locale du SDK (un seul compte) : `~/Library/Application Support/…/store`.
pub(crate) fn store_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("HOME absent")?;
    Ok(PathBuf::from(home).join("Library/Application Support/matrix-terminal-client/store"))
}

pub(crate) fn create_private_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("{} : {e}", dir.display()))
}

pub(crate) fn save_session(session: &OAuthSession) -> Result<(), String> {
    let json = serde_json::to_string(session).map_err(|e| e.to_string())?;
    store_secret("session", &json)
}

pub(crate) fn load_session() -> Result<OAuthSession, String> {
    let json = read_secret("session").map_err(|e| format!("session absente du Trousseau ({e})"))?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

/// Retire le compte du fichier de configuration : la fenêtre suivante
/// affichera l'écran de connexion.
pub(crate) fn forget_account() {
    // Aperçus d'images de ce compte (déchiffrés) : plus rien à garder.
    if let Ok(dir) = cache_subdir("previews") {
        purge_previews(&dir, Duration::ZERO);
    }
    if let Ok(path) = config::path()
        && let Ok(Some(mut config)) = config::load(&path)
    {
        config.account = None;
        let _ = config::save(&path, &config);
    }
}

/// Écrit (ou remplace) un secret dans le Trousseau de session.
pub(crate) fn store_secret(account: &str, secret: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let hex: String = secret.bytes().map(|b| format!("{b:02x}")).collect();
    let mut child = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Trousseau : {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(
            stdin,
            "add-generic-password -U -s {KEYCHAIN_SERVICE} -a {account} -w {hex}"
        )
        .map_err(|e| format!("Trousseau : {e}"))?;
    }
    child.wait().map_err(|e| format!("Trousseau : {e}"))?;
    // Vérifie que l'entrée est bien là (sans rien afficher).
    match read_secret(account) {
        Ok(found) if found == secret => Ok(()),
        _ => Err("Trousseau : écriture refusée".to_owned()),
    }
}

pub(crate) fn read_secret(account: &str) -> Result<String, String> {
    let output = std::process::Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            KEYCHAIN_SERVICE,
            "-a",
            account,
            "-w",
        ])
        .output()
        .map_err(|e| format!("Trousseau : {e}"))?;
    if !output.status.success() {
        return Err("Trousseau : entrée introuvable".to_owned());
    }
    let hex = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        })
        .collect::<Option<Vec<u8>>>()
        .ok_or("Trousseau : entrée illisible")?;
    String::from_utf8(bytes).map_err(|_| "Trousseau : entrée illisible".to_owned())
}

/// 32 octets aléatoires, en hexadécimal.
pub(crate) fn random_secret() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
