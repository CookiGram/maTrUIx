//! Seul endroit qui parle au serveur Matrix (matrix-sdk). Pour l'instant : la
//! découverte du serveur pour l'assistant de première connexion. La connexion
//! (OAuth 2.0 via MAS, dans le navigateur) et la synchronisation viendront ici.

use matrix_sdk::Client;
use matrix_sdk::sliding_sync::Version;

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
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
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
