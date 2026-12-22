//! Chiffrement : vérification de cet appareil et récupération des clés.

use super::*;

/// Chiffrement : sans téléchargement automatique de toute la sauvegarde ;
/// une clé manquante y est cherchée quand un message n'a pas pu être déchiffré.
pub(crate) fn encryption_settings() -> EncryptionSettings {
    EncryptionSettings {
        auto_enable_cross_signing: false,
        backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
        auto_enable_backups: false,
    }
}

/// Dit aux fenêtres si cet appareil est vérifié (signé par l'identité du compte).
/// Vérification en cours (une seule à la fois).
pub(crate) static FLOW: Mutex<Option<(VerificationRequest, Option<SasVerification>)>> =
    Mutex::new(None);

pub(crate) fn current_sas() -> Option<SasVerification> {
    FLOW.lock().ok()?.as_ref()?.1.clone()
}

pub(crate) async fn cancel_verification() {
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
pub(crate) async fn start_verification(client: &Client, apply: &Apply) {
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
pub(crate) async fn follow_request(client: Client, request: VerificationRequest, apply: Apply) {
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

pub(crate) async fn follow_sas(client: &Client, sas: SasVerification, apply: &Apply) {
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
pub(crate) const EMOJI_FR: [&str; 64] = [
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

pub(crate) async fn report_encryption(client: &Client, apply: &Apply) {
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
pub(crate) async fn recover(client: &Client, key: String, apply: &Apply) {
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
