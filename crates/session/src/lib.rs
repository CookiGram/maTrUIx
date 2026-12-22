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

mod account;
mod actions;
mod decode;
mod delivery;
mod history;
mod media;
#[cfg(test)]
mod reliability_tests;
mod verify;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use account::*;
pub use account::{Discovery, discover, login};
use actions::*;
use config::Config;
use decode::*;
use delivery::{Fault, Job, Ledger, MAX_WAIT, SendError, deliver, fault, is_local};
use engine::{
    Attachment, AttachmentKind, Command, Encryption, Engine, EventId, Message, RoomId, Target,
    UserId, Verify,
};
use futures_util::StreamExt;
use history::*;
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
use matrix_sdk::ruma::events::room::power_levels::{RoomPowerLevels, UserPowerLevel};
use matrix_sdk::ruma::events::room::redaction::SyncRoomRedactionEvent;
use matrix_sdk::ruma::events::space::child::SpaceChildEventContent;
use matrix_sdk::ruma::events::{AnySyncEphemeralRoomEvent, StateEventType};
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
use media::*;
use tokio::sync::mpsc;
use verify::*;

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
    let (typing, typing_jobs) = mpsc::unbounded_channel::<(RoomId, bool)>();
    tokio::spawn(tell_typing(client.clone(), typing_jobs));
    let sender = client.clone();
    let recovering = Arc::clone(&apply);
    tokio::spawn(async move {
        while let Some((command, local)) = outbox.recv().await {
            // Le message visé a pu recevoir son identifiant entre-temps.
            let command = resolved(command, &ledger);
            match command {
                Command::Send { .. } | Command::SendReply { .. } | Command::SendFile { .. } => {
                    let Some(local) = local else { continue };
                    if let Command::Send { target, .. } | Command::SendFile { target, .. } =
                        &command
                    {
                        let _ = typing.send((target.room().clone(), false));
                    } else if let Command::SendReply { room, .. } = &command {
                        let _ = typing.send((room.clone(), false));
                    }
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
                    let _ = typing.send((target.room().clone(), !text.trim().is_empty()));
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
                Command::Animate { room, message } => {
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    let (at, id) = (room.clone(), message.clone());
                    recovering(Box::new(move |e| {
                        let found = e.room(&at).and_then(|r| r.find(&id));
                        let _ = tx.send(found.and_then(|m| m.attachment.clone()));
                    }));
                    let (client, apply) = (sender.clone(), Arc::clone(&recovering));
                    // À part : un gros GIF ne retarde pas les autres actions.
                    tokio::spawn(async move {
                        let Ok(Some(attachment)) = rx.await else {
                            return;
                        };
                        let shown = Arc::clone(&apply);
                        if let Err(e) =
                            fetch_animation(client, room, message, attachment, apply).await
                        {
                            warn(&shown, e);
                        }
                    });
                }
                Command::LoadMembers { room } => {
                    let Some(room) = joined(&sender, &room) else {
                        continue;
                    };
                    let apply = Arc::clone(&recovering);
                    tokio::spawn(async move {
                        // La synchronisation n'apporte pas tous les membres.
                        match room.sync_members().await {
                            Ok(()) => upsert_room(&room, &apply).await,
                            Err(e) => warn(&apply, format!("Liste des membres incomplète : {e}")),
                        }
                    });
                }
                Command::SetTopic { room, topic } => {
                    if let Some(room) = joined(&sender, &room)
                        && let Err(e) = room.set_room_topic(&topic).await
                    {
                        // Remet à l'écran l'état du serveur.
                        upsert_room(&room, &recovering).await;
                        warn(&recovering, format!("Sujet non changé : {e}"));
                    }
                }
                Command::SetLevel { room, user, level } => {
                    if let Some(room) = joined(&sender, &room)
                        && let Err(e) = set_level(&room, &user, level).await
                    {
                        upsert_room(&room, &recovering).await;
                        warn(&recovering, format!("Droits non changés : {e}"));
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
                apply(Box::new(|e| {
                    e.clear_typing();
                    e.set_notice(OFFLINE);
                }));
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
        for event in &update.ephemeral {
            if let Ok(AnySyncEphemeralRoomEvent::Typing(typing)) = event.deserialize() {
                let id = RoomId(room_id.to_string());
                let users = typing.content.user_ids.iter();
                let users = users.map(|u| UserId(u.to_string())).collect();
                apply(Box::new(move |e| e.set_typing(&id, users)));
            }
        }
        if !update.ephemeral.is_empty() {
            apply(room_receipts(&room, false).await);
        }
    }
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
    let me = room.client().user_id().map(ToOwned::to_owned);
    let powers = room.power_levels().await.ok();
    let may = |check: &dyn Fn(&RoomPowerLevels, &matrix_sdk::ruma::UserId) -> bool| match (
        &me, &powers,
    ) {
        (Some(me), Some(powers)) => check(powers, me),
        _ => false,
    };
    let moderator = may(&|p, me| p.user_can_redact_event_of_other(me));
    let can_topic = may(&|p, me| p.user_can_send_state(me, StateEventType::RoomTopic));
    let can_levels = may(&|p, me| p.user_can_send_state(me, StateEventType::RoomPowerLevels));
    let default_level = powers.as_ref().map_or(0, |p| i64::from(p.users_default));
    let mut levels = std::collections::HashMap::new();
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
            if let Some(powers) = &powers {
                let level = match powers.for_user(member.user_id()) {
                    UserPowerLevel::Int(level) => i64::from(level),
                    _ => i64::MAX,
                };
                if level != default_level {
                    levels.insert(user.clone(), level);
                }
            }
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
        // Le salon d'abord : sans lui, ses membres seraient ignorés.
        e.upsert_room(id.clone(), &name, &topic);
        e.set_members(&id, members, direct);
        e.set_moderator(&id, moderator);
        e.set_rights(&id, levels, default_level, can_topic, can_levels);
        e.set_invite(&id, &name, None);
        e.set_muted(&id, muted);
        e.set_call(&id, video, call);
    }));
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

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

// Trousseau macOS par l'outil `security` d'Apple : signé et stable, il garde
// l'accès aux entrées qu'il a créées quand le client est recompilé (le client,
// non signé, ferait redemander l'autorisation à chaque version). Le secret
// passe par son entrée standard, jamais par la ligne de commande, et en
// hexadécimal (aucun caractère à protéger).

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
