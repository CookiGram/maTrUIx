//! Seul endroit qui parle au serveur Matrix (matrix-sdk) :
//! - découverte du serveur (assistant de première connexion) ;
//! - connexion OAuth 2.0 via MAS, dans le navigateur (SSO), retour sur un petit
//!   serveur local `127.0.0.1` ; aucun mot de passe ne passe par le client ;
//! - session gardée dans le Trousseau macOS, base locale du SDK chiffrée par une
//!   phrase secrète elle aussi dans le Trousseau ;
//! - synchronisation : salons et messages poussés dans le moteur, envois
//!   transmis au serveur.
//!
//! Rien n'est journalisé : ni jeton, ni contenu de message.

mod delivery;
#[cfg(test)]
mod reliability_tests;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use config::Config;
use delivery::{Fault, Job, Ledger, MAX_WAIT, SendError, deliver, fault, is_local};
use engine::{
    Attachment, AttachmentKind, Command, Encryption, Engine, EventId, Message, RoomId, Target,
    UserId, Verify,
};
use futures_util::StreamExt;
use matrix_sdk::RoomMemberships;
use matrix_sdk::attachment::AttachmentConfig;
use matrix_sdk::authentication::oauth::OAuthSession;
use matrix_sdk::authentication::oauth::registration::{
    ApplicationType, ClientMetadata, Localized, OAuthGrantType,
};
use matrix_sdk::config::SyncSettings;
use matrix_sdk::deserialized_responses::SyncOrStrippedState;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::encryption::verification::{
    SasState, SasVerification, Verification, VerificationRequest, VerificationRequestState,
};
use matrix_sdk::encryption::{BackupDownloadStrategy, EncryptionSettings};
use matrix_sdk::media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings};
use matrix_sdk::notification_settings::RoomNotificationMode;
use matrix_sdk::room::MessagesOptions;
use matrix_sdk::room::reply::{EnforceThread, Reply};
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType as CreateReceiptType;
use matrix_sdk::ruma::events::SyncStateEvent;
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::reaction::ReactionEventContent;
use matrix_sdk::ruma::events::receipt::{ReceiptThread, ReceiptType};
use matrix_sdk::ruma::events::relation::Annotation;
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::ruma::events::room::encrypted::Relation as EncryptedRelation;
use matrix_sdk::ruma::events::room::message::{
    AddMentions, MessageType, Relation, ReplacementMetadata, ReplyWithinThread,
    RoomMessageEventContent,
};
use matrix_sdk::ruma::events::room::redaction::SyncRoomRedactionEvent;
use matrix_sdk::ruma::events::space::child::SpaceChildEventContent;
use matrix_sdk::ruma::events::{
    AnySyncMessageLikeEvent, AnySyncTimelineEvent, Mentions, SyncMessageLikeEvent,
};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedTransactionId, UInt};
use matrix_sdk::sliding_sync::Version;
use matrix_sdk::store::RoomLoadSettings;
use matrix_sdk::sync::{JoinedRoomUpdate, SyncResponse};
use matrix_sdk::utils::UrlOrQuery;
use matrix_sdk::utils::local_server::LocalServerBuilder;
use matrix_sdk::{Client, Room, SessionChange};
use matrix_sdk::{ComposerDraft, ComposerDraftType};
use tokio::sync::mpsc;

/// Nom des entrées du Trousseau.
const KEYCHAIN_SERVICE: &str = "matrix-terminal-client";
/// Nom du client tel que MAS l'affiche à la connexion.
const CLIENT_NAME: &str = "maTrUIx";
/// Messages chargés par salon au démarrage.
const HISTORY: u32 = 60;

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

/// Fonction qui applique un changement au moteur partagé (et le diffuse).
pub type Apply = Arc<dyn Fn(Change) + Send + Sync>;

/// Une modification du moteur.
pub type Change = Box<dyn FnOnce(&mut Engine) + Send>;

/// Démarre la session dans un fil à part : restauration depuis le Trousseau,
/// chargement des salons, puis synchronisation continue. Renvoie de quoi
/// transmettre les commandes des fenêtres (envois) au serveur.
/// Affichage d'une alerte (titre, texte, adresse de la cible à ouvrir au
/// clic), décidée par le moteur : une seule par message, quel que soit le
/// nombre de fenêtres. Jamais le texte du message.
pub type Alert = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

/// Première attente avant de réessayer (doublée ensuite jusqu'à [`MAX_WAIT`]).
const PACE: Duration = Duration::from_secs(2);

/// Fin de la session.
#[derive(Debug)]
enum End {
    /// Refusée par le serveur : la prochaine ouverture repasse par le SSO.
    Rejected,
    /// Impossible de démarrer (Trousseau, base locale).
    Broken(String),
}

impl From<String> for End {
    fn from(text: String) -> Self {
        End::Broken(text)
    }
}

/// Une commande des fenêtres, avec le message local affiché si c'est un envoi.
type Order = (Command, Option<EventId>);

pub fn start(
    config: Config,
    apply: Apply,
    alert: Alert,
) -> impl Fn(&Command, Option<&EventId>) + Send + 'static {
    let (tx, rx) = mpsc::unbounded_channel::<Order>();
    std::thread::spawn(move || {
        let Ok(rt) = runtime() else { return };
        // Une coupure ne termine pas la session (voir `serve`) : on n'arrive ici
        // que si elle est refusée, ou n'a pas pu démarrer.
        let notify = Arc::clone(&apply);
        let text = match rt.block_on(run(config, apply, alert, rx)) {
            Ok(()) => return,
            Err(End::Rejected) => {
                forget_account();
                "Session expirée : quitte (q) et relance pour te reconnecter.".to_owned()
            }
            Err(End::Broken(e)) => format!("Session impossible à ouvrir : {e}"),
        };
        notify(Box::new(move |engine| {
            engine.set_loading(false);
            engine.set_notice(&text);
        }));
    });
    move |command: &Command, local: Option<&EventId>| {
        let _ = tx.send((command.clone(), local.cloned()));
    }
}

async fn run(
    config: Config,
    apply: Apply,
    alert: Alert,
    outbox: mpsc::UnboundedReceiver<Order>,
) -> Result<(), End> {
    apply(Box::new(|e| e.set_notice("Connexion au serveur…")));
    if let Ok(dir) = cache_subdir("previews") {
        purge_previews(&dir, Duration::from_secs(PREVIEW_DAYS * 24 * 3600));
    }
    let passphrase = read_secret("store")?;
    let session = load_session()?;
    let client = Client::builder()
        .homeserver_url(&config.server.homeserver)
        .sqlite_store(store_dir()?, Some(&passphrase))
        // Jetons d'accès MAS de courte durée : renouvelés automatiquement ;
        // la nouvelle session est gardée dans le Trousseau (voir plus bas).
        .handle_refresh_tokens()
        .with_encryption_settings(encryption_settings())
        .build()
        .await
        .map_err(|e| e.to_string())?;
    client
        .oauth()
        .restore_session(session, RoomLoadSettings::default())
        .await
        .map_err(|e| e.to_string())?;

    // Jetons renouvelés : la nouvelle session remplace l'ancienne dans le Trousseau.
    let watcher = client.clone();
    tokio::spawn(async move {
        let mut changes = watcher.subscribe_to_session_changes();
        while let Ok(change) = changes.recv().await {
            if matches!(change, SessionChange::TokensRefreshed)
                && let Some(session) = watcher.oauth().full_session()
            {
                let _ = save_session(&session);
            }
        }
    });

    serve(client, apply, alert, outbox, PACE).await
}

/// Attend avant un nouvel essai, de plus en plus longtemps.
async fn pause(wait: &mut Duration) {
    tokio::time::sleep(*wait).await;
    *wait = (*wait * 2).min(MAX_WAIT);
}

const OFFLINE: &str = "Hors ligne : reconnexion automatique…";

/// Session ouverte : chargement, puis synchronisation jusqu'à ce que le serveur
/// refuse la session. Une coupure réseau ne l'arrête pas : on réessaie.
async fn serve(
    client: Client,
    apply: Apply,
    alert: Alert,
    mut outbox: mpsc::UnboundedReceiver<Order>,
    pace: Duration,
) -> Result<(), End> {
    let me = client.user_id().map(|u| u.to_string()).unwrap_or_default();
    let my_name = client
        .account()
        .get_display_name()
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| me.clone());
    apply(Box::new(move |e| e.set_me(UserId(me), &my_name)));

    // Demandes de vérification venues d'une autre de mes sessions (Element).
    let verifying = Arc::clone(&apply);
    client.add_event_handler(
        move |event: ToDeviceKeyVerificationRequestEvent, client: Client| {
            let apply = Arc::clone(&verifying);
            async move {
                // Seulement mes propres sessions : vérifier cet appareil.
                if client.user_id() != Some(&*event.sender) {
                    return;
                }
                if let Some(request) = client
                    .encryption()
                    .get_verification_request(&event.sender, &event.content.transaction_id)
                    .await
                {
                    let _ = request.accept().await;
                    tokio::spawn(follow_request(client, request, apply));
                }
            }
        },
    );

    // 1. Ce que la base locale connaît déjà (salons et messages enregistrés par
    //    le SDK), affiché tout de suite et marqué lu ; le serveur n'est
    //    sollicité que pour compléter un historique trop court.
    apply(Box::new(|e| e.set_notice("Chargement des conversations…")));
    let known: HashSet<OwnedRoomId> = client
        .joined_rooms()
        .iter()
        .map(|r| r.room_id().to_owned())
        .collect();
    load_all(&client, &apply, &HashSet::new()).await;
    apply(Box::new(|e| e.set_loading(false)));
    // Envois des fenêtres vers le serveur ; clé de récupération du chiffrement.
    // Messages et fichiers ont chacun leur file : un gros fichier ne retarde pas
    // les messages, et une coupure ne bloque ni l'une ni les autres commandes.
    let ledger = Arc::new(Ledger::default());
    let (messages, message_jobs) = mpsc::unbounded_channel::<Job>();
    let (files, file_jobs) = mpsc::unbounded_channel::<Job>();
    for jobs in [message_jobs, file_jobs] {
        tokio::spawn(deliver(
            client.clone(),
            Arc::clone(&apply),
            Arc::clone(&ledger),
            jobs,
            pace,
        ));
    }
    let sender = client.clone();
    let recovering = Arc::clone(&apply);
    tokio::spawn(async move {
        while let Some((command, local)) = outbox.recv().await {
            // Le message visé a pu recevoir son identifiant entre-temps.
            let command = resolved(command, &ledger);
            match command {
                Command::Send { .. } | Command::SendReply { .. } | Command::SendFile { .. } => {
                    let Some(local) = local else { continue };
                    let queue = match &command {
                        Command::SendFile { .. } => &files,
                        Command::Send { target, .. } => {
                            ledger.draft_sent(target);
                            &messages
                        }
                        Command::SendReply { room, .. } => {
                            ledger.draft_sent(&Target::Room(room.clone()));
                            &messages
                        }
                        _ => continue,
                    };
                    let _ = queue.send(Job { command, local });
                }
                Command::Resend { ref message, .. } | Command::Discard { ref message, .. } => {
                    for queue in [&messages, &files] {
                        let _ = queue.send(Job {
                            command: command.clone(),
                            local: message.clone(),
                        });
                    }
                }
                Command::SetDraft { target, text } => {
                    ledger.draft_changed(&target);
                    save_draft(&sender, &target, &text).await;
                }
                Command::Download { source, name, open } => {
                    let text = match download(&sender, &source, &name, open).await {
                        Ok((saved, true)) => format!("Enregistré dans Téléchargements : {saved}"),
                        Ok((saved, false)) => {
                            format!("Enregistré dans Téléchargements, sans l'ouvrir : {saved}")
                        }
                        Err(e) => format!("Téléchargement impossible : {e}"),
                    };
                    recovering(Box::new(move |engine| engine.set_notice(&text)));
                }
                Command::Recover { key } => recover(&sender, key.0, &recovering).await,
                Command::MarkRead { target, up_to } => send_receipt(&sender, &target, &up_to).await,
                Command::React { room, target, key } => {
                    if let Err(e) = react(&sender, &room, &target, &key).await {
                        warn(&recovering, format!("Réaction non envoyée : {e}"));
                    }
                }
                Command::Unreact { room, reaction } => {
                    if let Err(e) = unreact(&sender, &room, &reaction).await {
                        warn(&recovering, format!("Réaction non retirée : {e}"));
                    }
                }
                Command::Edit { room, target, body } => {
                    if let Err(e) = edit_message(&sender, &room, &target, &body).await {
                        warn(
                            &recovering,
                            format!(
                                "Modification non envoyée, les autres voient l'ancien texte : {e}"
                            ),
                        );
                    }
                }
                Command::Delete {
                    room,
                    target,
                    author,
                    reason,
                } => delete_message(&sender, &room, &target, &author, &reason, &recovering).await,
                Command::VerifyStart => start_verification(&sender, &recovering).await,
                Command::OpenDirect { user } => {
                    let Ok(id) = matrix_sdk::ruma::OwnedUserId::try_from(user.0.as_str()) else {
                        continue;
                    };
                    if sender.get_dm_room(&id).is_none()
                        && let Err(e) = sender.create_dm(&id).await
                    {
                        let text = format!("Message direct impossible : {e}");
                        recovering(Box::new(move |engine| engine.set_notice(&text)));
                    }
                }
                Command::SetMuted { room, muted } => {
                    let Ok(id) = OwnedRoomId::try_from(room.0.as_str()) else {
                        continue;
                    };
                    let settings = sender.notification_settings().await;
                    let result = if muted {
                        settings
                            .set_room_notification_mode(&id, RoomNotificationMode::Mute)
                            .await
                    } else {
                        settings.delete_user_defined_room_rules(&id).await
                    };
                    if let Err(e) = result {
                        let text = format!("Réglage des alertes non enregistré : {e}");
                        recovering(Box::new(move |engine| engine.set_notice(&text)));
                    }
                }
                Command::AcceptInvite { room } => {
                    let Some(joined) = joined(&sender, &room) else {
                        continue;
                    };
                    match joined.join().await {
                        Ok(()) => {
                            let apply = Arc::clone(&recovering);
                            tokio::spawn(async move { load_cached(&joined, &apply, true).await });
                        }
                        Err(e) => {
                            let text = format!("Invitation non acceptée : {e}");
                            recovering(Box::new(move |engine| engine.set_notice(&text)));
                        }
                    }
                }
                Command::DeclineInvite { room } => {
                    if let Some(invited) = joined(&sender, &room)
                        && let Err(e) = invited.leave().await
                    {
                        let text = format!("Invitation non refusée : {e}");
                        recovering(Box::new(move |engine| engine.set_notice(&text)));
                    }
                }
                Command::LoadOlder { room } => {
                    let (client, apply) = (sender.clone(), Arc::clone(&recovering));
                    tokio::spawn(async move { load_older(&client, &room, &apply).await });
                }
                Command::VerifyAnswer { matches } => {
                    if let Some(sas) = current_sas() {
                        let _ = if matches {
                            sas.confirm().await
                        } else {
                            sas.mismatch().await
                        };
                    }
                }
                Command::VerifyCancel => cancel_verification().await,
            }
        }
    });

    // 2. Rattrapage depuis le dernier passage (jeton gardé dans la base
    //    locale) : seuls les messages arrivés entre-temps sont ajoutés, non lus.
    apply(Box::new(|e| e.set_notice("Synchronisation…")));
    let mut wait = pace;
    let first = loop {
        match client
            .sync_once(SyncSettings::default().timeout(Duration::ZERO))
            .await
        {
            Ok(response) => break response,
            Err(e) if fault(&e) == Fault::Rejected => return Err(End::Rejected),
            Err(_) => {
                apply(Box::new(|e| e.set_notice(OFFLINE)));
                pause(&mut wait).await;
            }
        }
    };
    load_all(&client, &apply, &known).await;
    for (room_id, update) in &first.rooms.joined {
        if known.contains(room_id)
            && let Some(room) = client.get_room(room_id)
        {
            catch_up(&room, update, &apply, pace);
        }
    }
    refresh_invites(&client, &apply).await;
    apply(Box::new(|e| e.set_notice("")));
    report_encryption(&client, &apply).await;

    // 3. Synchronisation continue : nouveaux salons et nouveaux messages. Le
    //    SDK repart du dernier jeton reçu.
    let mut wait = pace;
    let mut offline = false;
    loop {
        let settings = SyncSettings::default().timeout(Duration::from_secs(30));
        match client.sync_once(settings).await {
            Ok(response) => {
                wait = pace;
                if std::mem::take(&mut offline) {
                    apply(Box::new(|e| {
                        if e.notice() == OFFLINE {
                            e.set_notice("");
                        }
                    }));
                }
                receive(&client, response, &apply, &alert, pace).await;
            }
            Err(e) if fault(&e) == Fault::Rejected => return Err(End::Rejected),
            Err(_) => {
                offline = true;
                apply(Box::new(|e| e.set_notice(OFFLINE)));
                pause(&mut wait).await;
            }
        }
    }
}

/// Une réponse de synchronisation, appliquée au moteur.
async fn receive(
    client: &Client,
    response: SyncResponse,
    apply: &Apply,
    alert: &Alert,
    pace: Duration,
) {
    if !response.rooms.invited.is_empty() {
        refresh_invites(client, apply).await;
    }
    for room_id in response.rooms.left.keys() {
        let id = RoomId(room_id.to_string());
        apply(Box::new(move |e| e.remove_room(&id)));
    }
    for (room_id, update) in response.rooms.joined {
        let Some(room) = client.get_room(&room_id) else {
            continue;
        };
        upsert_room(&room, apply).await;
        if room.is_space() {
            continue;
        }
        // Tous les messages du salon d'un coup : un seul rafraîchissement.
        let mut changes = Vec::new();
        for event in &update.timeline.events {
            alert_if_needed(&room, event, alert).await;
            changes.extend(prepare(&room, event, apply).await);
        }
        if !changes.is_empty() {
            apply(Box::new(move |e| {
                for change in changes {
                    change(e);
                }
            }));
        }
        catch_up(&room, &update, apply, pace);
        // Accusés de lecture (les miens, posés depuis un autre client).
        if !update.ephemeral.is_empty() {
            apply(room_receipts(&room, false).await);
        }
    }
}

/// Le serveur n'a envoyé que la fin des nouveautés (`limited`, après une longue
/// absence) : va chercher le reste en arrière-plan.
fn catch_up(room: &Room, update: &JoinedRoomUpdate, apply: &Apply, pace: Duration) {
    if !update.timeline.limited || room.is_space() {
        return;
    }
    let before = update
        .timeline
        .events
        .iter()
        .filter_map(|e| e.event_id())
        .map(|id| EventId(id.to_string()))
        .collect();
    tokio::spawn(fill_gap(room.clone(), before, Arc::clone(apply), pace));
}

/// Pages lues au plus pour combler un trou (40 événements chacune).
const GAP_PAGES: usize = 25;

/// Remonte l'historique depuis `before` jusqu'à un message déjà affiché, et
/// insère à leur place, non lus, ceux qui manquaient.
async fn fill_gap(room: Room, before: Vec<EventId>, apply: Apply, pace: Duration) {
    let room_id = RoomId(room.room_id().to_string());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let asked = room_id.clone();
    apply(Box::new(move |e| {
        let _ = tx.send(e.room(&asked).map(|r| r.message_ids()).unwrap_or_default());
    }));
    let Ok(mut known) = rx.await else { return };
    for id in &before {
        known.remove(id);
    }
    let client = room.client();
    let Some(event_cache) = client.event_cache() else {
        return;
    };
    let Ok((cache, _handles)) = event_cache.room(room.room_id()).await else {
        return;
    };
    // Salon encore vide ici (on vient d'y entrer) : une page suffit.
    let pages = if known.is_empty() { 1 } else { GAP_PAGES };
    let mut found: Vec<TimelineEvent> = Vec::new();
    let mut reached = known.is_empty();
    let mut wait = pace;
    let mut page = 0;
    while page < pages {
        match cache.pagination().run_backwards_once(40).await {
            Ok(outcome) => {
                page += 1;
                let hit = outcome.events.iter().any(|e| {
                    e.event_id()
                        .is_some_and(|id| known.contains(&EventId(id.to_string())))
                });
                // Du plus récent au plus ancien.
                found.extend(outcome.events);
                if hit || outcome.reached_start {
                    reached = true;
                    break;
                }
            }
            // Coupure pendant la lecture : on reprend où on en était.
            Err(_) if wait < MAX_WAIT => pause(&mut wait).await,
            Err(_) => break,
        }
    }
    let me = me_in(&room).await;
    let mut missing = Vec::new();
    let mut others = Vec::new();
    for event in &found {
        let id = event.event_id().map(|id| EventId(id.to_string()));
        if id.is_some_and(|id| known.contains(&id)) {
            break;
        }
        match decode(event, &me) {
            Some(Decoded::Message(message, root)) => missing.push((message, root)),
            Some(other) => others.push(other),
            None => {}
        }
    }
    missing.reverse();
    others.reverse();
    let names = authors(&room, &missing, &apply).await;
    apply(Box::new(move |e| {
        add_names(e, names);
        e.insert_missing(&room_id, missing, &before);
        for decoded in others {
            apply_decoded(e, &room_id, decoded);
        }
        if !reached {
            let name = e.room(&room_id).map(|r| r.name.clone()).unwrap_or_default();
            e.set_notice(&format!(
                "Longue absence : des messages plus anciens manquent dans {name}."
            ));
        }
    }));
}

/// Alertes coupées pour ce salon (règle de notification Matrix « muet »).
async fn is_muted(room: &Room) -> bool {
    room.client()
        .notification_settings()
        .await
        .get_user_defined_room_notification_mode(room.room_id())
        .await
        == Some(RoomNotificationMode::Mute)
}

/// Invitations en attente : salon, nom, et personne qui invite.
async fn refresh_invites(client: &Client, apply: &Apply) {
    for room in client.invited_rooms() {
        let id = RoomId(room.room_id().to_string());
        let name = room
            .display_name()
            .await
            .map(|n| n.to_string())
            .unwrap_or_else(|_| id.0.clone());
        let inviter = match room.invite_details().await {
            Ok(invite) => invite
                .inviter
                .and_then(|m| m.display_name().map(str::to_owned))
                .unwrap_or_else(|| invite.inviter_id.to_string()),
            Err(_) => "quelqu'un".to_owned(),
        };
        if let Some(mxc) = room.avatar_url() {
            fetch_avatar(room.client(), id.0.clone(), mxc, Arc::clone(apply));
        }
        apply(Box::new(move |e| e.set_invite(&id, &name, Some(&inviter))));
    }
}

async fn upsert_room(room: &Room, apply: &Apply) {
    // Espace (groupe de salons) : pas une conversation, mais un filtre.
    if room.is_space() {
        let id = RoomId(room.room_id().to_string());
        let name = room
            .display_name()
            .await
            .map(|n| n.to_string())
            .unwrap_or_else(|_| id.0.clone());
        let mut children = Vec::new();
        if let Ok(events) = room
            .get_state_events_static::<SpaceChildEventContent>()
            .await
        {
            for raw in events {
                if let Ok(SyncOrStrippedState::Sync(SyncStateEvent::Original(e))) =
                    raw.deserialize()
                    && !e.content.via.is_empty()
                {
                    children.push(RoomId(e.state_key.to_string()));
                }
            }
        }
        apply(Box::new(move |e| e.upsert_space(id, &name, children)));
        return;
    }
    let id = RoomId(room.room_id().to_string());
    let name = room
        .display_name()
        .await
        .map(|n| n.to_string())
        .unwrap_or_else(|_| id.0.clone());
    let topic = room.topic().unwrap_or_default();
    if let Some(mxc) = room.avatar_url() {
        fetch_avatar(room.client(), id.0.clone(), mxc, Arc::clone(apply));
    }
    let moderator = match (room.client().user_id(), room.power_levels().await) {
        (Some(me), Ok(levels)) => levels.user_can_redact_event_of_other(me),
        _ => false,
    };
    let muted = is_muted(room).await;
    // Salon vidéo (MSC3417, ou l'ancien type d'Element) et appel en cours (MatrixRTC).
    let video = room.is_call()
        || matches!(room.room_type(), Some(t) if t.to_string() == "io.element.video");
    let call: Vec<UserId> = room
        .active_room_call_participants()
        .into_iter()
        .map(|u| UserId(u.to_string()))
        .collect();
    // Membres présents (noms connus du moteur), et la personne d'un message direct.
    let mut members = Vec::new();
    let mut names = Vec::new();
    if let Ok(list) = room.members_no_sync(RoomMemberships::JOIN).await {
        for member in list {
            let user = UserId(member.user_id().to_string());
            names.push((user.clone(), member.name().to_owned()));
            members.push(user);
        }
    }
    let direct = if room.is_direct().await.unwrap_or(false) {
        room.direct_targets()
            .iter()
            .find_map(|t| t.as_user_id().map(|u| UserId(u.to_string())))
    } else {
        None
    };
    apply(Box::new(move |e| {
        for (user, name) in names {
            if e.display_name(&user) != name {
                e.add_member(user, &name);
            }
        }
        e.set_members(&id, members, direct);
        e.upsert_room(id.clone(), &name, &topic);
        e.set_moderator(&id, moderator);
        e.set_invite(&id, &name, None);
        e.set_muted(&id, muted);
        e.set_call(&id, video, call);
    }));
}

/// Chiffrement : sans téléchargement automatique de toute la sauvegarde ;
/// une clé manquante y est cherchée quand un message n'a pas pu être déchiffré.
fn encryption_settings() -> EncryptionSettings {
    EncryptionSettings {
        auto_enable_cross_signing: false,
        backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
        auto_enable_backups: false,
    }
}

/// Dit aux fenêtres si cet appareil est vérifié (signé par l'identité du compte).
/// Vérification en cours (une seule à la fois).
static FLOW: Mutex<Option<(VerificationRequest, Option<SasVerification>)>> = Mutex::new(None);

fn current_sas() -> Option<SasVerification> {
    FLOW.lock().ok()?.as_ref()?.1.clone()
}

async fn cancel_verification() {
    let flow = FLOW.lock().ok().and_then(|mut f| f.take());
    if let Some((request, sas)) = flow {
        match sas {
            Some(sas) => {
                let _ = sas.cancel().await;
            }
            None => {
                let _ = request.cancel().await;
            }
        }
    }
}

/// `V` puis Tab : demande de vérification envoyée à mes autres sessions.
async fn start_verification(client: &Client, apply: &Apply) {
    let set = |v: Option<Verify>| {
        apply(Box::new(move |e| e.set_verify(v)));
    };
    let Some(me) = client.user_id() else { return };
    let identity = match client.encryption().get_user_identity(me).await {
        Ok(Some(identity)) => identity,
        _ => {
            set(Some(Verify::Cancelled(
                "Aucune identité de chiffrement : utilise plutôt la clé de récupération.".into(),
            )));
            return;
        }
    };
    match identity.request_verification().await {
        Ok(request) => {
            tokio::spawn(follow_request(client.clone(), request, Arc::clone(apply)));
        }
        Err(e) => set(Some(Verify::Cancelled(format!("Demande impossible : {e}")))),
    }
}

/// Suit une demande de vérification jusqu'aux emoji, puis jusqu'au bout.
async fn follow_request(client: Client, request: VerificationRequest, apply: Apply) {
    if let Ok(mut flow) = FLOW.lock() {
        *flow = Some((request.clone(), None));
    }
    apply(Box::new(|e| e.set_verify(Some(Verify::Waiting))));
    let mut changes = request.changes();
    while let Some(state) = changes.next().await {
        match state {
            VerificationRequestState::Ready { .. } if request.we_started() => {
                if let Ok(Some(sas)) = request.start_sas().await {
                    follow_sas(&client, sas, &apply).await;
                    return;
                }
            }
            VerificationRequestState::Transitioned {
                verification: Verification::SasV1(sas),
            } => {
                if !sas.we_started() {
                    let _ = sas.accept().await;
                }
                follow_sas(&client, sas, &apply).await;
                return;
            }
            VerificationRequestState::Cancelled(info) => {
                let reason = info.reason().to_owned();
                apply(Box::new(move |e| {
                    e.set_verify(Some(Verify::Cancelled(format!(
                        "Vérification annulée : {reason}"
                    ))))
                }));
                return;
            }
            VerificationRequestState::Done => return,
            _ => {}
        }
    }
}

async fn follow_sas(client: &Client, sas: SasVerification, apply: &Apply) {
    if let Ok(mut flow) = FLOW.lock()
        && let Some(flow) = flow.as_mut()
    {
        flow.1 = Some(sas.clone());
    }
    let mut changes = sas.changes();
    while let Some(state) = changes.next().await {
        match state {
            SasState::KeysExchanged {
                emojis: Some(emojis),
                ..
            } => {
                let list: Vec<(String, String)> = emojis
                    .indices
                    .iter()
                    .zip(emojis.emojis.iter())
                    .map(|(&i, emoji)| {
                        let name = EMOJI_FR
                            .get(usize::from(i))
                            .copied()
                            .unwrap_or(emoji.description);
                        (emoji.symbol.to_owned(), name.to_owned())
                    })
                    .collect();
                apply(Box::new(move |e| e.set_verify(Some(Verify::Compare(list)))));
            }
            SasState::Done { .. } => {
                apply(Box::new(|e| e.set_verify(Some(Verify::Done))));
                report_encryption(client, apply).await;
                // Clés de la sauvegarde, maintenant accessibles.
                let _ = client.encryption().backups().wait_for_steady_state().await;
                break;
            }
            SasState::Cancelled(info) => {
                let reason = info.reason().to_owned();
                apply(Box::new(move |e| {
                    e.set_verify(Some(Verify::Cancelled(format!(
                        "Vérification annulée : {reason}"
                    ))))
                }));
                break;
            }
            _ => {}
        }
    }
    if let Ok(mut flow) = FLOW.lock() {
        *flow = None;
    }
}

/// Noms des 64 emoji de la vérification (spécification Matrix), en français.
const EMOJI_FR: [&str; 64] = [
    "Chien",
    "Chat",
    "Lion",
    "Cheval",
    "Licorne",
    "Cochon",
    "Éléphant",
    "Lapin",
    "Panda",
    "Coq",
    "Manchot",
    "Tortue",
    "Poisson",
    "Poulpe",
    "Papillon",
    "Fleur",
    "Arbre",
    "Cactus",
    "Champignon",
    "Globe",
    "Lune",
    "Nuage",
    "Feu",
    "Banane",
    "Pomme",
    "Fraise",
    "Maïs",
    "Pizza",
    "Gâteau",
    "Cœur",
    "Sourire",
    "Robot",
    "Chapeau",
    "Lunettes",
    "Clé à molette",
    "Père Noël",
    "Pouce levé",
    "Parapluie",
    "Sablier",
    "Réveil",
    "Cadeau",
    "Ampoule",
    "Livre",
    "Crayon",
    "Trombone",
    "Ciseaux",
    "Cadenas",
    "Clé",
    "Marteau",
    "Téléphone",
    "Drapeau",
    "Train",
    "Vélo",
    "Avion",
    "Fusée",
    "Trophée",
    "Ballon",
    "Guitare",
    "Trompette",
    "Cloche",
    "Ancre",
    "Casque audio",
    "Dossier",
    "Épingle",
];

async fn report_encryption(client: &Client, apply: &Apply) {
    let verified = match client.encryption().get_own_device().await {
        Ok(Some(device)) => device.is_cross_signed_by_owner(),
        _ => false,
    };
    let state = if verified {
        Encryption::Verified
    } else {
        Encryption::Unverified
    };
    apply(Box::new(move |e| e.set_encryption(state)));
}

/// Clé de récupération (celle d'Element) : ouvre le stockage des secrets,
/// importe les clés de signature croisée et de sauvegarde (l'appareil devient
/// vérifié), télécharge les clés de chaque salon puis recharge les historiques,
/// déchiffrés. La clé n'est ni gardée ni affichée.
async fn recover(client: &Client, key: String, apply: &Apply) {
    apply(Box::new(|e| {
        e.set_notice("Vérification de la clé de récupération…")
    }));
    if let Err(e) = client.encryption().recovery().recover(key.trim()).await {
        let text = format!("Clé de récupération refusée : {e}");
        apply(Box::new(move |engine| engine.set_notice(&text)));
        return;
    }
    report_encryption(client, apply).await;
    apply(Box::new(|e| {
        e.set_notice("Appareil vérifié : déchiffrement des messages…")
    }));
    let mut loads = tokio::task::JoinSet::new();
    for room in client.joined_rooms() {
        let apply = Arc::clone(apply);
        let backups = client.encryption().backups();
        loads.spawn(async move {
            let _ = backups.download_room_keys_for_room(room.room_id()).await;
            load_room(&room, &apply).await;
        });
    }
    while loads.join_next().await.is_some() {}
    apply(Box::new(|e| {
        e.set_notice("Appareil vérifié : messages chiffrés lisibles.")
    }));
}

/// Vignettes déjà demandées (une seule fois par personne ou salon et par image).
static REQUESTED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Télécharge la vignette d'un avatar (96 px) dans le cache local, en tâche de
/// fond, puis donne son chemin au moteur.
fn fetch_avatar(client: Client, key: String, mxc: OwnedMxcUri, apply: Apply) {
    let request_key = format!("{key} {mxc}");
    if let Ok(mut requested) = REQUESTED.lock()
        && !requested.insert(request_key)
    {
        return;
    }
    tokio::spawn(async move {
        let Ok(dir) = cache_dir() else { return };
        let name: String = mxc
            .as_str()
            .trim_start_matches("mxc://")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = dir.join(name);
        if !path.exists() {
            let request = MediaRequestParameters {
                source: MediaSource::Plain(mxc),
                format: MediaFormat::Thumbnail(MediaThumbnailSettings::new(
                    UInt::from(96u32),
                    UInt::from(96u32),
                )),
            };
            let Ok(bytes) = client.media().get_media_content(&request, true).await else {
                return;
            };
            if write_private(&path, &bytes).is_err() {
                return;
            }
        }
        let path = path.to_string_lossy().into_owned();
        apply(Box::new(move |e| e.set_avatar(&key, &path)));
    });
}

/// Cache des vignettes : `~/Library/Caches/matrix-terminal-client/avatars`.
fn cache_dir() -> Result<PathBuf, String> {
    cache_subdir("avatars")
}

fn cache_subdir(name: &str) -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("HOME absent")?;
    let dir = PathBuf::from(home)
        .join("Library/Caches/matrix-terminal-client")
        .join(name);
    create_private_dir(&dir)?;
    Ok(dir)
}

fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    std::fs::rename(&tmp, path)
}

/// Charge tous les salons en parallèle (voir [`load_cached`]) ; ceux de
/// `loaded` le sont déjà : seules leurs nouveautés s'ajoutent.
async fn load_all(client: &Client, apply: &Apply, loaded: &HashSet<OwnedRoomId>) {
    let mut loads = tokio::task::JoinSet::new();
    for room in client.joined_rooms() {
        let apply = Arc::clone(apply);
        let first = !loaded.contains(room.room_id());
        loads.spawn(async move { load_cached(&room, &apply, first).await });
    }
    while loads.join_next().await.is_some() {}
}

/// Messages d'un salon depuis le cache du SDK, enregistré sur disque. Au
/// premier passage, l'historique est complété jusqu'à [`HISTORY`] messages (le
/// cache lit d'abord le disque, puis le serveur s'il manque des messages) et
/// tout est marqué lu. Ensuite, seuls les nouveaux messages s'ajoutent.
/// Messages plus anciens : une page du cache d'événements du SDK (sur
/// disque, sinon le serveur), insérée au début de la conversation.
async fn load_older(client: &Client, room_id: &RoomId, apply: &Apply) {
    let Some(room) = joined(client, room_id) else {
        return;
    };
    let Some(event_cache) = client.event_cache() else {
        return;
    };
    let Ok((cache, _handles)) = event_cache.room(room.room_id()).await else {
        return;
    };
    let me = me_in(&room).await;
    let mut older = Vec::new();
    let mut others = Vec::new();
    let mut complete = false;
    // Quelques pages au plus, jusqu'à au moins un message.
    for _ in 0..4 {
        let outcome = match cache.pagination().run_backwards_once(40).await {
            Ok(outcome) => outcome,
            Err(e) => {
                let text = format!("Historique indisponible : {e}");
                apply(Box::new(move |engine| engine.set_notice(&text)));
                return;
            }
        };
        complete = outcome.reached_start;
        // Les événements arrivent du plus récent au plus ancien.
        let mut page = Vec::new();
        let mut page_others = Vec::new();
        for event in outcome.events.iter().rev() {
            match decode(event, &me) {
                Some(Decoded::Message(message, root)) => page.push((message, root)),
                Some(other) => page_others.push(other),
                None => {}
            }
        }
        page.append(&mut older);
        older = page;
        others.extend(page_others);
        if complete || !older.is_empty() {
            break;
        }
    }
    let names = authors(&room, &older, apply).await;
    let room_id = room_id.clone();
    apply(Box::new(move |e| {
        add_names(e, names);
        e.prepend_history(&room_id, older, complete);
        for decoded in others {
            apply_decoded(e, &room_id, decoded);
        }
    }));
}

/// Noms des auteurs de ces messages ; demande au passage avatars et aperçus.
async fn authors(
    room: &Room,
    messages: &[(Message, Option<EventId>)],
    apply: &Apply,
) -> Vec<(UserId, String)> {
    let senders: std::collections::HashSet<&UserId> =
        messages.iter().map(|(m, _)| &m.sender).collect();
    let mut names = Vec::new();
    for sender in senders {
        if let Ok(Some(member)) = room.get_member_no_sync(&sender_id(sender)).await {
            if let Some(mxc) = member.avatar_url() {
                fetch_avatar(
                    room.client(),
                    sender.0.clone(),
                    mxc.to_owned(),
                    Arc::clone(apply),
                );
            }
            if let Some(name) = member.display_name() {
                names.push((sender.clone(), name.to_owned()));
            }
        }
    }
    for (message, _) in messages {
        if let Some(a) = &message.attachment
            && a.kind == AttachmentKind::Image
        {
            fetch_preview(
                room.client(),
                RoomId(room.room_id().to_string()),
                message.id.clone(),
                a.source.clone(),
                Arc::clone(apply),
            );
        }
    }
    names
}

fn add_names(e: &mut Engine, names: Vec<(UserId, String)>) {
    for (sender, name) in names {
        if e.display_name(&sender) != name {
            e.add_member(sender, &name);
        }
    }
}

/// Modification, réaction ou suppression, appliquée au moteur.
fn apply_decoded(e: &mut Engine, room: &RoomId, decoded: Decoded) {
    match decoded {
        Decoded::Message(..) => {}
        Decoded::Edit { target, body } => {
            e.edit(room, &target, &body);
        }
        Decoded::Reaction {
            target,
            key,
            sender,
            id,
        } => e.react(room, &target, &key, sender, id),
        Decoded::Redaction { target } => e.redact(room, &target),
    }
}

async fn load_cached(room: &Room, apply: &Apply, first: bool) {
    if room.is_space() {
        if first {
            upsert_room(room, apply).await;
        }
        return;
    }
    let client = room.client();
    let Some(event_cache) = client.event_cache() else {
        if first {
            load_room(room, apply).await;
        }
        return;
    };
    let Ok((cache, _handles)) = event_cache.room(room.room_id()).await else {
        if first {
            load_room(room, apply).await;
        }
        return;
    };
    if first {
        upsert_room(room, apply).await;
        let mut known = cache.events().await.map(|e| e.len()).unwrap_or(0);
        // Quelques tours au plus : le cache rend parfois moins que demandé.
        for _ in 0..3 {
            let missing = (HISTORY as usize).saturating_sub(known);
            if missing == 0 {
                break;
            }
            match cache.pagination().run_backwards_once(missing as u16).await {
                Ok(outcome) if !outcome.reached_start => {}
                _ => break,
            }
            known = cache.events().await.map(|e| e.len()).unwrap_or(known);
        }
    }
    // Tout le salon d'un coup (et marqué lu dans la même modification au
    // premier passage) : les fenêtres ne voient pas défiler des non-lus
    // transitoires, que Rex signalerait chacun (bip).
    let mut changes = Vec::new();
    if let Ok(events) = cache.events().await {
        for event in &events {
            changes.extend(prepare(room, event, apply).await);
        }
    }
    // Positions de lecture du serveur (partagées avec Element) ; au premier
    // passage, ce qui n'a pas d'accusé est considéré comme lu.
    let receipts = room_receipts(room, first).await;
    // Brouillons gardés dans la base locale (chiffrée) : celui du salon et
    // ceux des fils connus, au premier passage seulement.
    let mut drafts = Vec::new();
    if first {
        let rid = RoomId(room.room_id().to_string());
        let mut roots: Vec<Option<OwnedEventId>> = vec![None];
        if let Ok(events) = cache.events().await {
            for event in &events {
                if let Some(Decoded::Message(_, Some(root))) = decode(event, &Me::default())
                    && let Ok(id) = OwnedEventId::try_from(root.0.as_str())
                    && !roots.contains(&Some(id.clone()))
                {
                    roots.push(Some(id));
                }
            }
        }
        for root in roots {
            if let Ok(Some(draft)) = room.load_composer_draft(root.as_deref()).await
                && !draft.plain_text.is_empty()
            {
                let target = match root {
                    Some(root) => Target::Thread(rid.clone(), EventId(root.to_string())),
                    None => Target::Room(rid.clone()),
                };
                drafts.push((target, draft.plain_text));
            }
        }
    }
    apply(Box::new(move |e| {
        for change in changes {
            change(e);
        }
        receipts(e);
        // Un brouillon déjà commencé dans une fenêtre n'est pas écrasé.
        for (target, text) in drafts {
            if e.draft(&target).is_empty() {
                e.set_draft(&target, text);
            }
        }
    }));
}

/// Brouillon rangé dans la base locale du SDK (chiffrée) ; vide : effacé.
async fn save_draft(client: &Client, target: &Target, text: &str) {
    let (room, root) = match target {
        Target::Room(room) => (room, None),
        Target::Thread(room, root) => (room, OwnedEventId::try_from(root.0.as_str()).ok()),
    };
    let Some(room) = joined(client, room) else {
        return;
    };
    let _ = if text.is_empty() {
        room.clear_composer_draft(root.as_deref()).await
    } else {
        room.save_composer_draft(
            ComposerDraft {
                plain_text: text.to_owned(),
                html_text: None,
                draft_type: ComposerDraftType::NewMessage,
                attachments: Vec::new(),
            },
            root.as_deref(),
        )
        .await
    };
}

/// Mes accusés de lecture dans ce salon (conversation et chaque fil connu),
/// sous forme de modification du moteur.
async fn room_receipts(room: &Room, initial: bool) -> Change {
    let room_id = RoomId(room.room_id().to_string());
    let Some(me) = room.client().user_id().map(ToOwned::to_owned) else {
        return Box::new(|_| {});
    };
    // Conversation : le plus récent des accusés « principal » et « sans fil ».
    let mut main: Option<(OwnedEventId, u64)> = None;
    for thread in [ReceiptThread::Main, ReceiptThread::Unthreaded] {
        if let Ok(Some((id, receipt))) = room
            .load_user_receipt(ReceiptType::Read, &thread, &me)
            .await
        {
            let ts = receipt.ts.map(|t| u64::from(t.0)).unwrap_or(0);
            if main.as_ref().is_none_or(|(_, best)| ts > *best) {
                main = Some((id, ts));
            }
        }
    }
    // Fils : ceux du cache du salon.
    let mut roots = std::collections::BTreeSet::new();
    if let Some(cache) = room.client().event_cache()
        && let Ok((cache, _handles)) = cache.room(room.room_id()).await
        && let Ok(events) = cache.events().await
    {
        let me = me_in(room).await;
        for event in &events {
            if let Some(Decoded::Message(_, Some(root))) = decode(event, &me) {
                roots.insert(root);
            }
        }
    }
    let mut threads = Vec::new();
    for root in roots {
        let Ok(owned) = OwnedEventId::try_from(root.0.as_str()) else {
            continue;
        };
        let last = room
            .load_user_receipt(ReceiptType::Read, &ReceiptThread::Thread(owned), &me)
            .await
            .ok()
            .flatten()
            .map(|(id, _)| EventId(id.to_string()));
        threads.push((root, last));
    }
    let main = main.map(|(id, _)| EventId(id.to_string()));
    Box::new(move |e| e.apply_receipts(&room_id, main.as_ref(), &threads, initial))
}

fn joined(client: &Client, room: &RoomId) -> Option<Room> {
    OwnedRoomId::try_from(room.0.as_str())
        .ok()
        .and_then(|id| client.get_room(&id))
}

/// Salon et message visés, ou la raison pour laquelle on ne peut pas agir.
fn locate(client: &Client, room: &RoomId, id: &EventId) -> Result<(Room, OwnedEventId), String> {
    if is_local(id) {
        return Err("ce message n'est pas encore envoyé".to_owned());
    }
    let room = joined(client, room).ok_or("salon inconnu")?;
    let id = OwnedEventId::try_from(id.0.as_str()).map_err(|e| e.to_string())?;
    Ok((room, id))
}

fn warn(apply: &Apply, text: String) {
    apply(Box::new(move |engine| engine.set_notice(&text)));
}

/// Commande dont le message visé porte l'identifiant du serveur, s'il vient
/// d'être envoyé d'ici.
fn resolved(mut command: Command, ledger: &Ledger) -> Command {
    match &mut command {
        Command::React { target, .. }
        | Command::Edit { target, .. }
        | Command::Delete { target, .. } => *target = ledger.resolve(target),
        Command::MarkRead { up_to, .. } => *up_to = ledger.resolve(up_to),
        _ => {}
    }
    command
}

/// Réaction (emoji) à un message.
async fn react(client: &Client, room: &RoomId, target: &EventId, key: &str) -> Result<(), String> {
    let (room, target) = locate(client, room, target)?;
    let content = ReactionEventContent::new(Annotation::new(target, key.to_owned()));
    room.send(content).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Retire une réaction (suppression de son événement).
async fn unreact(client: &Client, room: &RoomId, reaction: &EventId) -> Result<(), String> {
    if reaction.0.starts_with(engine::LOCAL_REACTION) {
        return Ok(());
    }
    let (room, id) = locate(client, room, reaction)?;
    room.redact(&id, None, None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Nouveau texte d'un de mes messages (remplacement Matrix, compatible Element).
async fn edit_message(
    client: &Client,
    room: &RoomId,
    target: &EventId,
    body: &str,
) -> Result<(), String> {
    let (room, target) = locate(client, room, target)?;
    let content = RoomMessageEventContent::text_markdown(body)
        .make_replacement(ReplacementMetadata::new(target, None));
    room.send(content).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Suppression d'un message. Celle du message d'un autre (modération) est
/// notée dans le journal local, sans le contenu du message.
async fn delete_message(
    client: &Client,
    room: &RoomId,
    target: &EventId,
    author: &UserId,
    reason: &str,
    apply: &Apply,
) {
    let (Some(joined_room), Ok(id)) = (
        joined(client, room),
        OwnedEventId::try_from(target.0.as_str()),
    ) else {
        return;
    };
    let reason = Some(reason.trim()).filter(|r| !r.is_empty());
    let result = joined_room.redact(&id, reason, None).await;
    let mine = client.user_id().is_some_and(|me| me.as_str() == author.0);
    if let Err(e) = &result {
        let text = format!("Suppression refusée : {e}");
        apply(Box::new(move |engine| engine.set_notice(&text)));
    }
    if !mine {
        log_moderation(&format!(
            "suppression {} salon={} message={} auteur={} motif={}",
            if result.is_ok() { "faite" } else { "refusée" },
            room.0,
            target.0,
            author.0,
            if reason.is_some() { "oui" } else { "non" },
        ));
    }
}

/// Journal local des actions de modération (horodatées, sans contenu de
/// message) : `~/Library/Application Support/matrix-terminal-client/moderation.log`.
fn log_moderation(line: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let path = PathBuf::from(home)
        .join("Library/Application Support/matrix-terminal-client/moderation.log");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
    {
        let _ = writeln!(file, "{stamp} {line}");
    }
}

/// Accusé de lecture vers le serveur (visible des autres membres, comme dans
/// Element). Les échos locaux, pas encore revenus du serveur, sont ignorés.
async fn send_receipt(client: &Client, target: &Target, up_to: &EventId) {
    let Ok(event) = OwnedEventId::try_from(up_to.0.as_str()) else {
        return;
    };
    if is_local(up_to) {
        return;
    }
    let Some(room) = OwnedRoomId::try_from(target.room().0.as_str())
        .ok()
        .and_then(|id| client.get_room(&id))
    else {
        return;
    };
    let thread = match target {
        Target::Room(_) => ReceiptThread::Main,
        Target::Thread(_, root) => match OwnedEventId::try_from(root.0.as_str()) {
            Ok(root) => ReceiptThread::Thread(root),
            Err(_) => return,
        },
    };
    let _ = room
        .send_single_receipt(CreateReceiptType::Read, thread, event)
        .await;
}

/// Messages déjà signalés (une alerte par message, une seule fois).
static ALERTED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Alerte pour un nouveau message qui me mentionne, ou dans une conversation
/// directe. Le texte du message n'y figure jamais.
async fn alert_if_needed(room: &Room, event: &TimelineEvent, alert: &Alert) {
    let me = me_in(room).await;
    let Some(Decoded::Message(message, root)) = decode(event, &me) else {
        return;
    };
    if message.sender.0 == me.id {
        return;
    }
    let direct = room.is_direct().await.unwrap_or(false);
    if !message.mention && !direct {
        return;
    }
    if is_muted(room).await {
        return;
    }
    if let Ok(mut seen) = ALERTED.lock()
        && !seen.insert(message.id.0.clone())
    {
        return;
    }
    let room_name = room
        .display_name()
        .await
        .map(|n| n.to_string())
        .unwrap_or_default();
    let who = match room.get_member_no_sync(&sender_id(&message.sender)).await {
        Ok(Some(member)) => member.name().to_owned(),
        _ => message.sender.0.clone(),
    };
    let text = if message.mention {
        format!("{who} te mentionne dans {room_name}")
    } else {
        format!("Nouveau message de {who}")
    };
    let room_id = engine::RoomId(room.room_id().to_string());
    let target = match root {
        Some(root) => engine::Target::Thread(room_id, root),
        None => engine::Target::Room(room_id),
    };
    alert("maTrUIx", &text, &target.to_address());
}

/// Historique récent demandé au serveur (après récupération des clés, pour
/// relire les messages déchiffrés).
async fn load_room(room: &Room, apply: &Apply) {
    if room.is_space() {
        return;
    }
    upsert_room(room, apply).await;
    let mut options = MessagesOptions::backward();
    options.limit = UInt::from(HISTORY);
    let mut changes = Vec::new();
    if let Ok(messages) = room.messages(options).await {
        // Du plus récent au plus ancien : remis dans l'ordre, les racines de
        // fil arrivent avant leurs réponses.
        for event in messages.chunk.iter().rev() {
            changes.extend(prepare(room, event, apply).await);
        }
    }
    let receipts = room_receipts(room, true).await;
    apply(Box::new(move |e| {
        for change in changes {
            change(e);
        }
        receipts(e);
    }));
}

/// Modification du moteur qui ajoute un événement (avec le nom de l'auteur),
/// sans l'appliquer : un chargement en applique plusieurs d'un coup.
/// Qui je suis dans ce salon (identifiant, partie locale, nom affiché).
async fn me_in(room: &Room) -> Me {
    let id = room
        .client()
        .user_id()
        .map(|u| u.to_string())
        .unwrap_or_default();
    let local = id
        .trim_start_matches('@')
        .split(':')
        .next()
        .unwrap_or("")
        .to_owned();
    let name = match room
        .get_member_no_sync(&sender_id(&UserId(id.clone())))
        .await
    {
        Ok(Some(member)) => member.display_name().unwrap_or("").to_owned(),
        _ => String::new(),
    };
    Me { id, local, name }
}

async fn prepare(room: &Room, event: &TimelineEvent, apply: &Apply) -> Option<Change> {
    let me = me_in(room).await;
    let room_id = RoomId(room.room_id().to_string());
    let (message, root) = match decode(event, &me)? {
        Decoded::Message(message, root) => (message, root),
        Decoded::Edit { target, body } => {
            return Some(Box::new(move |e| {
                e.edit(&room_id, &target, &body);
            }));
        }
        Decoded::Reaction {
            target,
            key,
            sender,
            id,
        } => {
            return Some(Box::new(move |e| {
                e.react(&room_id, &target, &key, sender, id)
            }));
        }
        Decoded::Redaction { target } => {
            return Some(Box::new(move |e| e.redact(&room_id, &target)));
        }
    };
    if let Some(a) = &message.attachment
        && a.kind == AttachmentKind::Image
    {
        fetch_preview(
            room.client(),
            room_id.clone(),
            message.id.clone(),
            a.source.clone(),
            Arc::clone(apply),
        );
    }
    let sender = message.sender.clone();
    let name = match room.get_member_no_sync(&sender_id(&sender)).await {
        Ok(Some(member)) => {
            if let Some(mxc) = member.avatar_url() {
                fetch_avatar(
                    room.client(),
                    sender.0.clone(),
                    mxc.to_owned(),
                    Arc::clone(apply),
                );
            }
            member.display_name().map(str::to_owned)
        }
        _ => None,
    };
    let id = RoomId(room.room_id().to_string());
    Some(Box::new(move |e| {
        if let Some(name) = name
            && e.display_name(&sender) != name
        {
            e.add_member(sender, &name);
        }
        let _ = e.receive_event(&id, message, root.as_ref());
    }))
}

fn sender_id(user: &UserId) -> matrix_sdk::ruma::OwnedUserId {
    matrix_sdk::ruma::OwnedUserId::try_from(user.0.as_str())
        .unwrap_or_else(|_| matrix_sdk::ruma::owned_user_id!("@inconnu:invalid"))
}

/// Ce qu'un événement de la conversation change.
#[allow(clippy::large_enum_variant)] // valeur de passage, surtout des messages
enum Decoded {
    Message(Message, Option<EventId>),
    Edit {
        target: EventId,
        body: String,
    },
    Reaction {
        target: EventId,
        key: String,
        sender: UserId,
        id: EventId,
    },
    Redaction {
        target: EventId,
    },
}

/// Qui je suis, pour repérer les mentions.
#[derive(Default)]
struct Me {
    id: String,
    local: String,
    name: String,
}

fn decode(event: &TimelineEvent, me: &Me) -> Option<Decoded> {
    let any = event.raw().deserialize().ok()?;
    let id = EventId(any.event_id().to_string());
    let sender = UserId(any.sender().to_string());
    let stamp = u64::from(any.origin_server_ts().as_secs());
    let minute = local_minute(stamp);
    let mut mention = false;
    let mut attachment = None;
    let mut reply_to = None;
    let (body, root) = match any {
        AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
            SyncMessageLikeEvent::Original(e),
        )) => {
            let root = match &e.content.relates_to {
                Some(Relation::Replacement(r)) => {
                    return Some(Decoded::Edit {
                        target: EventId(r.event_id.to_string()),
                        body: r.new_content.msgtype.body().to_owned(),
                    });
                }
                Some(Relation::Thread(t)) => Some(EventId(t.event_id.to_string())),
                Some(Relation::Reply(r)) => {
                    reply_to = Some(EventId(r.in_reply_to.event_id.to_string()));
                    None
                }
                _ => None,
            };
            let mut body = e.content.body().to_owned();
            if reply_to.is_some() {
                body = strip_reply_fallback(&body);
            }
            if let Some((found, caption)) = attachment_of(&e.content.msgtype) {
                body = caption.unwrap_or_default();
                attachment = Some(found);
            }
            if sender.0 != me.id {
                mention = mentions_me(e.content.mentions.as_ref(), &body, me);
            }
            (body, root)
        }
        AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomEncrypted(
            SyncMessageLikeEvent::Original(e),
        )) => {
            let root = match &e.content.relates_to {
                Some(EncryptedRelation::Replacement(_)) => return None,
                Some(EncryptedRelation::Thread(t)) => Some(EventId(t.event_id.to_string())),
                _ => None,
            };
            (
                "🔒 Message chiffré illisible : vérifie cet appareil (touche V)".to_owned(),
                root,
            )
        }
        AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::Reaction(
            SyncMessageLikeEvent::Original(e),
        )) => {
            return Some(Decoded::Reaction {
                target: EventId(e.content.relates_to.event_id.to_string()),
                key: e.content.relates_to.key.clone(),
                sender,
                id,
            });
        }
        AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomRedaction(
            SyncRoomRedactionEvent::Original(e),
        )) => {
            let target = e.redacts.clone().or_else(|| e.content.redacts.clone())?;
            return Some(Decoded::Redaction {
                target: EventId(target.to_string()),
            });
        }
        // Message déjà supprimé quand on le charge.
        AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
            SyncMessageLikeEvent::Redacted(_),
        )) => ("Message supprimé".to_owned(), None),
        _ => return None,
    };
    let redacted = matches!(
        event.raw().deserialize(),
        Ok(AnySyncTimelineEvent::MessageLike(
            AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Redacted(_))
        ))
    );
    Some(Decoded::Message(
        Message {
            id,
            sender,
            body,
            minute,
            pending: false,
            failed: false,
            orphan_of: None,
            stamp,
            edited: false,
            redacted,
            mention,
            reactions: Vec::new(),
            reply_to,
            attachment,
        },
        root,
    ))
}

/// Citation de repli des anciens clients (« > <@a:b> … » puis une ligne
/// vide) : retirée, la citation est affichée à partir du message d'origine.
fn strip_reply_fallback(body: &str) -> String {
    if !body.starts_with("> <") {
        return body.to_owned();
    }
    let mut lines = body.lines().skip_while(|l| l.starts_with('>'));
    let rest: Vec<&str> = lines.by_ref().skip_while(|l| l.trim().is_empty()).collect();
    rest.join("\n")
}

/// Pièce jointe d'un message Matrix, et sa légende éventuelle.
fn attachment_of(msgtype: &MessageType) -> Option<(Attachment, Option<String>)> {
    fn dim(v: Option<UInt>) -> Option<u32> {
        v.and_then(|v| u32::try_from(u64::from(v)).ok())
    }
    let (kind, body, filename, source, size, width, height) = match msgtype {
        MessageType::Image(c) => {
            let info = c.info.as_deref();
            (
                AttachmentKind::Image,
                &c.body,
                &c.filename,
                &c.source,
                info.and_then(|i| i.size),
                dim(info.and_then(|i| i.width)),
                dim(info.and_then(|i| i.height)),
            )
        }
        MessageType::Video(c) => {
            let info = c.info.as_deref();
            (
                AttachmentKind::Video,
                &c.body,
                &c.filename,
                &c.source,
                info.and_then(|i| i.size),
                dim(info.and_then(|i| i.width)),
                dim(info.and_then(|i| i.height)),
            )
        }
        MessageType::Audio(c) => (
            AttachmentKind::Audio,
            &c.body,
            &c.filename,
            &c.source,
            c.info.as_deref().and_then(|i| i.size),
            None,
            None,
        ),
        MessageType::File(c) => (
            AttachmentKind::File,
            &c.body,
            &c.filename,
            &c.source,
            c.info.as_deref().and_then(|i| i.size),
            None,
            None,
        ),
        _ => return None,
    };
    // Matrix : `body` est le nom du fichier, sauf si `filename` est donné ;
    // `body` est alors une légende.
    let (name, caption) = match filename {
        Some(f) if f != body => (f.clone(), Some(body.clone())),
        _ => (body.clone(), None),
    };
    Some((
        Attachment {
            kind,
            name,
            size: size.map(u64::from),
            width,
            height,
            source: serde_json::to_string(source).ok()?,
            preview: None,
        },
        caption,
    ))
}

/// Aperçu d'une image reçue (vignette 640 px), téléchargé en arrière-plan
/// dans le cache privé ; le moteur reçoit son chemin.
fn fetch_preview(client: Client, room: RoomId, id: EventId, source: String, apply: Apply) {
    if let Ok(mut requested) = REQUESTED.lock()
        && !requested.insert(format!("aperçu {source}"))
    {
        return;
    }
    tokio::spawn(async move {
        let Ok(source) = serde_json::from_str::<MediaSource>(&source) else {
            return;
        };
        let Ok(dir) = cache_subdir("previews") else {
            return;
        };
        let path = dir.join(safe_name(&id.0));
        if !path.exists() {
            let request = MediaRequestParameters {
                source,
                format: MediaFormat::Thumbnail(MediaThumbnailSettings::new(
                    UInt::from(640u32),
                    UInt::from(480u32),
                )),
            };
            let Ok(bytes) = client.media().get_media_content(&request, true).await else {
                return;
            };
            if write_private(&path, &bytes).is_err() {
                return;
            }
        }
        let path = path.to_string_lossy().into_owned();
        apply(Box::new(move |e| e.set_preview(&room, &id, &path)));
    });
}

fn safe_name(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Type MIME d'après l'extension du fichier envoyé.
fn mime_of(path: &std::path::Path) -> mime::Mime {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let text = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    };
    text.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM)
}

/// Envoie un fichier local, dans le salon ou dans le fil `root`.
async fn send_file(
    client: &Client,
    room: &RoomId,
    root: Option<OwnedEventId>,
    path: &str,
    txn: OwnedTransactionId,
) -> Result<OwnedEventId, SendError> {
    let room = joined(client, room).ok_or_else(|| "salon inconnu".to_owned())?;
    let path = std::path::Path::new(path);
    let data = tokio::fs::read(path)
        .await
        .map_err(|e| format!("lecture de {} : {e}", path.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fichier".to_owned());
    let mut config = AttachmentConfig::new().txn_id(txn);
    if let Some(root) = root {
        config = config.reply(Some(Reply {
            event_id: root,
            enforce_thread: EnforceThread::Threaded(ReplyWithinThread::No),
            add_mentions: AddMentions::No,
        }));
    }
    let sent = room
        .send_attachment(name, &mime_of(path), data, config)
        .await?;
    Ok(sent.event_id)
}

/// Télécharge une pièce jointe dans ~/Downloads (sans écraser) et l'ouvre.
async fn download(
    client: &Client,
    source: &str,
    name: &str,
    open: bool,
) -> Result<(String, bool), String> {
    let source: MediaSource = serde_json::from_str(source).map_err(|e| e.to_string())?;
    let request = MediaRequestParameters {
        source,
        format: MediaFormat::File,
    };
    let bytes = client
        .media()
        .get_media_content(&request, true)
        .await
        .map_err(|e| e.to_string())?;
    let home = std::env::var_os("HOME").ok_or("HOME absent")?;
    let dir = PathBuf::from(home).join("Downloads");
    // Nom sans chemin : un nom venu du serveur ne doit pas sortir du dossier.
    let clean = std::path::Path::new(name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .unwrap_or_else(|| "piece-jointe".to_owned());
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_owned(), format!(".{e}")),
        _ => (clean.clone(), String::new()),
    };
    let mut path = dir.join(&clean);
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(format!("{stem} ({n}){ext}"));
    }
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| e.to_string())?;
    // Marque « venu d'Internet » : macOS contrôle le fichier avant de le lancer.
    // Sans elle, on n'ouvre rien.
    let open = quarantine(&path).is_ok() && open;
    if open {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(&path)
            .spawn();
    }
    let saved = path.file_name().unwrap_or_default().to_string_lossy();
    Ok((saved.into_owned(), open))
}

/// Pose la quarantaine de macOS, comme un navigateur sur un téléchargement.
fn quarantine(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let value = format!("0083;{stamp:x};maTrUIx;");
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY : chaînes C terminées, et longueur exacte de `value`.
    let status = unsafe {
        libc::setxattr(
            path.as_ptr(),
            c"com.apple.quarantine".as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Durée de vie des aperçus d'images (gardés déchiffrés sur ce Mac).
const PREVIEW_DAYS: u64 = 30;

/// Efface les aperçus de plus de [`PREVIEW_DAYS`] jours ; ils sont
/// retéléchargés si on les revoit.
fn purge_previews(dir: &std::path::Path, older_than: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > older_than);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Me mentionne-t-on ? Mentions explicites (Matrix 1.7) d'abord, sinon mon
/// identifiant ou mon nom dans le texte.
fn mentions_me(mentions: Option<&Mentions>, body: &str, me: &Me) -> bool {
    if let Some(m) = mentions {
        return m.room || m.user_ids.iter().any(|u| u.as_str() == me.id);
    }
    let text = body.to_lowercase();
    [&me.id, &me.local, &me.name]
        .into_iter()
        .filter(|w| w.chars().count() >= 3)
        .any(|w| text.contains(&w.to_lowercase()))
}

/// Minutes depuis minuit, heure locale.
fn local_minute(secs: u64) -> u32 {
    let t = secs as libc::time_t;
    // SAFETY : `localtime_r` remplit la structure fournie, sans état partagé.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    };
    (tm.tm_hour * 60 + tm.tm_min) as u32
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

/// Base locale du SDK (un seul compte) : `~/Library/Application Support/…/store`.
fn store_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("HOME absent")?;
    Ok(PathBuf::from(home).join("Library/Application Support/matrix-terminal-client/store"))
}

fn create_private_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("{} : {e}", dir.display()))
}

// Trousseau macOS par l'outil `security` d'Apple : signé et stable, il garde
// l'accès aux entrées qu'il a créées quand le client est recompilé (le client,
// non signé, ferait redemander l'autorisation à chaque version). Le secret
// passe par son entrée standard, jamais par la ligne de commande, et en
// hexadécimal (aucun caractère à protéger).

fn save_session(session: &OAuthSession) -> Result<(), String> {
    let json = serde_json::to_string(session).map_err(|e| e.to_string())?;
    store_secret("session", &json)
}

fn load_session() -> Result<OAuthSession, String> {
    let json = read_secret("session").map_err(|e| format!("session absente du Trousseau ({e})"))?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

/// Retire le compte du fichier de configuration : la fenêtre suivante
/// affichera l'écran de connexion.
fn forget_account() {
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
fn store_secret(account: &str, secret: &str) -> Result<(), String> {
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

fn read_secret(account: &str) -> Result<String, String> {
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
fn random_secret() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod reply_tests {
    #[test]
    fn quarantaine_posee_et_apercus_purges() {
        let dir = std::env::temp_dir().join(format!("session-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("reçu.command");
        std::fs::write(&file, "x").unwrap();
        super::quarantine(&file).unwrap();
        let read = std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&read.stdout).starts_with("0083;"));
        super::purge_previews(&dir, std::time::Duration::from_secs(60));
        assert!(file.exists());
        super::purge_previews(&dir, std::time::Duration::ZERO);
        assert!(!file.exists());
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn citation_de_repli_retiree() {
        let body = "> <@alice:exemple.org> Question ?\n> suite\n\nRéponse\nsur deux lignes";
        assert_eq!(
            super::strip_reply_fallback(body),
            "Réponse\nsur deux lignes"
        );
        assert_eq!(super::strip_reply_fallback("> cité seul"), "> cité seul");
    }
}
