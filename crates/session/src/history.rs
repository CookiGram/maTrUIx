//! Conversations : chargement depuis le cache, historique plus ancien, messages
//! manqués et accusés de lecture.

use super::*;

/// Messages chargés par salon au démarrage.
pub(crate) const HISTORY: u32 = 60;

/// Le serveur n'a envoyé que la fin des nouveautés (`limited`, après une longue
/// absence) : va chercher le reste en arrière-plan.
pub(crate) fn catch_up(room: &Room, update: &JoinedRoomUpdate, apply: &Apply, pace: Duration) {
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
pub(crate) const GAP_PAGES: usize = 25;

/// Remonte l'historique depuis `before` jusqu'à un message déjà affiché, et
/// insère à leur place, non lus, ceux qui manquaient.
pub(crate) async fn fill_gap(room: Room, before: Vec<EventId>, apply: Apply, pace: Duration) {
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

/// Charge tous les salons en parallèle (voir [`load_cached`]) ; ceux de
/// `loaded` le sont déjà : seules leurs nouveautés s'ajoutent.
pub(crate) async fn load_all(client: &Client, apply: &Apply, loaded: &HashSet<OwnedRoomId>) {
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
pub(crate) async fn load_older(client: &Client, room_id: &RoomId, apply: &Apply) {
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
pub(crate) async fn authors(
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

pub(crate) fn add_names(e: &mut Engine, names: Vec<(UserId, String)>) {
    for (sender, name) in names {
        if e.display_name(&sender) != name {
            e.add_member(sender, &name);
        }
    }
}

/// Modification, réaction ou suppression, appliquée au moteur.
pub(crate) fn apply_decoded(e: &mut Engine, room: &RoomId, decoded: Decoded) {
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

pub(crate) async fn load_cached(room: &Room, apply: &Apply, first: bool) {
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

/// Mes accusés de lecture dans ce salon (conversation et chaque fil connu),
/// sous forme de modification du moteur.
pub(crate) async fn room_receipts(room: &Room, initial: bool) -> Change {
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

/// Historique récent demandé au serveur (après récupération des clés, pour
/// relire les messages déchiffrés).
pub(crate) async fn load_room(room: &Room, apply: &Apply) {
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

pub(crate) async fn prepare(room: &Room, event: &TimelineEvent, apply: &Apply) -> Option<Change> {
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
