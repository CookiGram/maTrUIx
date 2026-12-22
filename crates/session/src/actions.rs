//! Actions des fenêtres transmises au serveur : réactions, modifications,
//! suppressions, accusés de lecture, brouillons.

use super::*;

/// Brouillon rangé dans la base locale du SDK (chiffrée) ; vide : effacé.
pub(crate) async fn save_draft(client: &Client, target: &Target, text: &str) {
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

pub(crate) fn joined(client: &Client, room: &RoomId) -> Option<Room> {
    OwnedRoomId::try_from(room.0.as_str())
        .ok()
        .and_then(|id| client.get_room(&id))
}

/// Salon et message visés, ou la raison pour laquelle on ne peut pas agir.
pub(crate) fn locate(
    client: &Client,
    room: &RoomId,
    id: &EventId,
) -> Result<(Room, OwnedEventId), String> {
    if is_local(id) {
        return Err("ce message n'est pas encore envoyé".to_owned());
    }
    let room = joined(client, room).ok_or("salon inconnu")?;
    let id = OwnedEventId::try_from(id.0.as_str()).map_err(|e| e.to_string())?;
    Ok((room, id))
}

pub(crate) fn warn(apply: &Apply, text: String) {
    apply(Box::new(move |engine| engine.set_notice(&text)));
}

/// Commande dont le message visé porte l'identifiant du serveur, s'il vient
/// d'être envoyé d'ici.
pub(crate) fn resolved(mut command: Command, ledger: &Ledger) -> Command {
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
pub(crate) async fn react(
    client: &Client,
    room: &RoomId,
    target: &EventId,
    key: &str,
) -> Result<(), String> {
    let (room, target) = locate(client, room, target)?;
    let content = ReactionEventContent::new(Annotation::new(target, key.to_owned()));
    room.send(content).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Retire une réaction (suppression de son événement).
pub(crate) async fn unreact(
    client: &Client,
    room: &RoomId,
    reaction: &EventId,
) -> Result<(), String> {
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
pub(crate) async fn edit_message(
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
pub(crate) async fn delete_message(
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

/// Dit aux autres que j'écris, ou que j'ai fini. Le signal s'éteint seul au bout
/// de 4 s sans frappe ; le SDK n'en envoie pas plus d'un toutes les 3 s.
/// Sans importance : un échec est ignoré, et seul le dernier état compte.
pub(crate) async fn tell_typing(
    client: Client,
    mut jobs: tokio::sync::mpsc::UnboundedReceiver<(RoomId, bool)>,
) {
    while let Some((room, typing)) = jobs.recv().await {
        let mut latest = std::collections::HashMap::from([(room, typing)]);
        while let Ok((room, typing)) = jobs.try_recv() {
            latest.insert(room, typing);
        }
        for (room, typing) in latest {
            if let Some(room) = joined(&client, &room) {
                let limit = std::time::Duration::from_secs(5);
                let _ = tokio::time::timeout(limit, room.typing_notice(typing)).await;
            }
        }
    }
}

/// Droits d'un membre ; noté dans le journal de modération.
pub(crate) async fn set_level(room: &Room, user: &UserId, level: i64) -> Result<(), String> {
    let id = matrix_sdk::ruma::OwnedUserId::try_from(user.0.as_str()).map_err(|e| e.to_string())?;
    let value = matrix_sdk::ruma::Int::try_from(level).map_err(|e| e.to_string())?;
    let result = room.update_power_levels(vec![(&id, value)]).await;
    log_moderation(&format!(
        "droits {} salon={} membre={} niveau={level}",
        if result.is_ok() {
            "changés"
        } else {
            "refusés"
        },
        room.room_id(),
        user.0,
    ));
    result.map(|_| ()).map_err(|e| e.to_string())
}

/// Journal local des actions de modération (horodatées, sans contenu de
/// message) : `~/Library/Application Support/matrix-terminal-client/moderation.log`.
pub(crate) fn log_moderation(line: &str) {
    // Les tests n'écrivent pas dans le vrai journal.
    if cfg!(test) {
        return;
    }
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
pub(crate) async fn send_receipt(client: &Client, target: &Target, up_to: &EventId) {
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
