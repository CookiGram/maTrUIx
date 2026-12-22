//! Envoi fiable : un message reste « en attente » tant que le serveur ne l'a
//! pas accepté, repart tout seul après une coupure, et n'est marqué « échec »
//! que si le serveur le refuse. Chaque message garde le même numéro de
//! transaction d'un essai à l'autre : le serveur ne peut pas le doubler.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{Command, EventId, Target};
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::events::relation::{Reply as ReplyRelation, Thread};
use matrix_sdk::ruma::events::room::message::{Relation, RoomMessageEventContent};
use matrix_sdk::ruma::{OwnedEventId, OwnedTransactionId, TransactionId};
use matrix_sdk::{Client, Error, HttpError, RefreshTokenError};
use tokio::sync::mpsc;

use crate::{Apply, joined, save_draft, send_file};

/// Attente la plus longue entre deux essais.
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(30);

/// Ce qu'une erreur veut dire pour la suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// La session est refusée pour de bon : il faut se reconnecter.
    Rejected,
    /// Coupure réseau ou serveur momentanément indisponible : réessayer.
    Transient,
    /// Refus : réessayer ne changerait rien.
    Permanent,
}

pub(crate) fn fault(error: &Error) -> Fault {
    match error {
        Error::Http(e) => http_fault(e),
        _ => Fault::Permanent,
    }
}

fn http_fault(error: &HttpError) -> Fault {
    match error {
        HttpError::Reqwest(_) => Fault::Transient,
        HttpError::Cached(inner) => http_fault(inner),
        // Renouvellement du jeton : seul un refus explicite met fin à la session.
        HttpError::RefreshToken(e) if refresh_rejected(e) => Fault::Rejected,
        HttpError::RefreshToken(_) => Fault::Transient,
        _ => match error.client_api_error_kind() {
            Some(ErrorKind::UnknownToken(_)) => Fault::Rejected,
            Some(ErrorKind::LimitExceeded(_)) => Fault::Transient,
            _ if error
                .as_client_api_error()
                .is_some_and(|e| e.status_code.is_server_error()) =>
            {
                Fault::Transient
            }
            _ => Fault::Permanent,
        },
    }
}

fn refresh_rejected(error: &RefreshTokenError) -> bool {
    use matrix_sdk::authentication::oauth::OAuthError;
    use matrix_sdk::authentication::oauth::error::{
        BasicErrorResponseType, OAuthRequestError as RequestTokenError,
    };
    match error {
        RefreshTokenError::RefreshTokenRequired => true,
        RefreshTokenError::MatrixAuth(e) => {
            matches!(e.client_api_error_kind(), Some(ErrorKind::UnknownToken(_)))
        }
        RefreshTokenError::OAuth(e) => matches!(
            &**e,
            OAuthError::RefreshToken(RequestTokenError::ServerResponse(r))
                if *r.error() == BasicErrorResponseType::InvalidGrant
        ),
    }
}

/// Échec d'un essai d'envoi.
pub(crate) enum SendError {
    /// À réessayer.
    Later,
    /// Refusé, avec la raison à afficher.
    Refused(String),
}

impl From<Error> for SendError {
    fn from(error: Error) -> Self {
        match fault(&error) {
            Fault::Transient => SendError::Later,
            _ => SendError::Refused(error.to_string()),
        }
    }
}

impl From<String> for SendError {
    fn from(text: String) -> Self {
        SendError::Refused(text)
    }
}

/// Un envoi à faire, et le message local qui le représente à l'écran.
pub(crate) struct Job {
    pub command: Command,
    pub local: EventId,
}

/// Ce que les files d'envoi (messages, fichiers) et la boucle des commandes
/// partagent.
#[derive(Default)]
pub(crate) struct Ledger {
    /// Identifiants donnés par le serveur aux messages envoyés d'ici : une
    /// réponse peut viser un message qui était encore local à l'écran.
    sent: Mutex<HashMap<EventId, EventId>>,
    /// Cibles où un nouveau brouillon a été commencé depuis le dernier envoi.
    drafting: Mutex<HashSet<Target>>,
}

impl Ledger {
    pub fn draft_changed(&self, target: &Target) {
        if let Ok(mut d) = self.drafting.lock() {
            d.insert(target.clone());
        }
    }

    pub fn draft_sent(&self, target: &Target) {
        if let Ok(mut d) = self.drafting.lock() {
            d.remove(target);
        }
    }

    fn is_drafting(&self, target: &Target) -> bool {
        self.drafting.lock().is_ok_and(|d| d.contains(target))
    }

    /// Identifiant du serveur pour ce message (le même s'il en vient déjà).
    pub fn resolve(&self, id: &EventId) -> EventId {
        self.sent
            .lock()
            .ok()
            .and_then(|s| s.get(id).cloned())
            .unwrap_or_else(|| id.clone())
    }

    fn event_id(&self, id: &EventId) -> Result<OwnedEventId, String> {
        let id = self.resolve(id);
        if is_local(&id) {
            return Err("le message visé n'est pas encore envoyé".to_owned());
        }
        OwnedEventId::try_from(id.0.as_str()).map_err(|e| e.to_string())
    }
}

/// Identifiant donné par le moteur (`$ev12`), pas encore par le serveur.
pub(crate) fn is_local(id: &EventId) -> bool {
    id.0.strip_prefix("$ev")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// Traite une file d'envois dans l'ordre. `pace` : première attente après un
/// échec passager, doublée ensuite jusqu'à [`MAX_WAIT`].
pub(crate) async fn deliver(
    client: Client,
    apply: Apply,
    ledger: Arc<Ledger>,
    mut jobs: mpsc::UnboundedReceiver<Job>,
    pace: Duration,
) {
    let mut refused: HashMap<EventId, (Command, OwnedTransactionId)> = HashMap::new();
    while let Some(Job { command, local }) = jobs.recv().await {
        let (command, txn) = match command {
            // Les deux files reçoivent ces commandes : celle qui ne connaît pas
            // le message les ignore.
            Command::Resend { .. } => match refused.remove(&local) {
                Some(found) => found,
                None => continue,
            },
            Command::Discard { .. } => {
                refused.remove(&local);
                continue;
            }
            other => (other, TransactionId::new()),
        };
        let Some(target) = target_of(&command) else {
            continue;
        };
        let room = target.room().clone();
        let mut wait = pace;
        loop {
            match attempt(&client, &command, &txn, &ledger).await {
                Ok(id) => {
                    let id = EventId(id.to_string());
                    if let Ok(mut sent) = ledger.sent.lock() {
                        sent.insert(local.clone(), id.clone());
                    }
                    // Le brouillon enregistré n'est effacé qu'une fois le
                    // message accepté, et jamais si un autre est commencé.
                    if !matches!(command, Command::SendFile { .. }) && !ledger.is_drafting(&target)
                    {
                        save_draft(&client, &target, "").await;
                    }
                    apply(Box::new(move |e| e.confirm_sent(&room, &local, &id)));
                    break;
                }
                Err(SendError::Later) => {
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(MAX_WAIT);
                }
                Err(SendError::Refused(reason)) => {
                    refused.insert(local.clone(), (command, txn));
                    apply(Box::new(move |e| {
                        e.mark_failed(&room, &local);
                        e.set_notice(&format!("Message non envoyé : {reason}"));
                    }));
                    break;
                }
            }
        }
    }
}

fn target_of(command: &Command) -> Option<Target> {
    match command {
        Command::Send { target, .. } | Command::SendFile { target, .. } => Some(target.clone()),
        Command::SendReply { room, .. } => Some(Target::Room(room.clone())),
        _ => None,
    }
}

async fn attempt(
    client: &Client,
    command: &Command,
    txn: &OwnedTransactionId,
    ledger: &Ledger,
) -> Result<OwnedEventId, SendError> {
    let (target, content) = match command {
        Command::Send { target, body } => {
            let mut content = RoomMessageEventContent::text_markdown(body);
            if let Target::Thread(_, root) = target {
                let root = ledger.event_id(root)?;
                content.relates_to = Some(Relation::Thread(Thread::without_fallback(root)));
            }
            (target.clone(), content)
        }
        Command::SendReply {
            room,
            body,
            reply_to,
        } => {
            let mut content = RoomMessageEventContent::text_markdown(body);
            let id = ledger.event_id(reply_to)?;
            content.relates_to = Some(Relation::Reply(ReplyRelation::with_event_id(id)));
            (Target::Room(room.clone()), content)
        }
        Command::SendFile { target, path } => {
            let root = match target {
                Target::Room(_) => None,
                Target::Thread(_, root) => Some(ledger.event_id(root)?),
            };
            return send_file(client, target.room(), root, path, txn.clone()).await;
        }
        _ => return Err("commande inattendue".to_owned().into()),
    };
    let room = joined(client, target.room()).ok_or_else(|| "salon inconnu".to_owned())?;
    let sent = room
        .send(content)
        .with_transaction_id(txn.clone())
        .await
        .map_err(SendError::from)?;
    Ok(sent.response.event_id)
}
