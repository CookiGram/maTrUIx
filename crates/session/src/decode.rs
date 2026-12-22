//! Événements Matrix traduits pour le moteur : messages, modifications,
//! réactions, suppressions, pièces jointes, mentions.

use super::*;

/// Modification du moteur qui ajoute un événement (avec le nom de l'auteur),
/// sans l'appliquer : un chargement en applique plusieurs d'un coup.
/// Qui je suis dans ce salon (identifiant, partie locale, nom affiché).
pub(crate) async fn me_in(room: &Room) -> Me {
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

pub(crate) fn sender_id(user: &UserId) -> matrix_sdk::ruma::OwnedUserId {
    matrix_sdk::ruma::OwnedUserId::try_from(user.0.as_str())
        .unwrap_or_else(|_| matrix_sdk::ruma::owned_user_id!("@inconnu:invalid"))
}

/// Ce qu'un événement de la conversation change.
#[allow(clippy::large_enum_variant)] // valeur de passage, surtout des messages
pub(crate) enum Decoded {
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
pub(crate) struct Me {
    pub id: String,
    pub local: String,
    pub name: String,
}

pub(crate) fn decode(event: &TimelineEvent, me: &Me) -> Option<Decoded> {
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
pub(crate) fn strip_reply_fallback(body: &str) -> String {
    if !body.starts_with("> <") {
        return body.to_owned();
    }
    let mut lines = body.lines().skip_while(|l| l.starts_with('>'));
    let rest: Vec<&str> = lines.by_ref().skip_while(|l| l.trim().is_empty()).collect();
    rest.join("\n")
}

/// Pièce jointe d'un message Matrix, et sa légende éventuelle.
pub(crate) fn attachment_of(msgtype: &MessageType) -> Option<(Attachment, Option<String>)> {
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
    let animated = match msgtype {
        MessageType::Image(c) => match c.info.as_deref().and_then(|i| i.mimetype.as_deref()) {
            Some(mime) => mime == "image/gif",
            None => engine::is_gif(&name),
        },
        _ => false,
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
            animated,
            animation: None,
        },
        caption,
    ))
}

/// Me mentionne-t-on ? Mentions explicites (Matrix 1.7) d'abord, sinon mon
/// identifiant ou mon nom dans le texte.
pub(crate) fn mentions_me(mentions: Option<&Mentions>, body: &str, me: &Me) -> bool {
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
pub(crate) fn local_minute(secs: u64) -> u32 {
    let t = secs as libc::time_t;
    // SAFETY : `localtime_r` remplit la structure fournie, sans état partagé.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    };
    (tm.tm_hour * 60 + tm.tm_min) as u32
}
