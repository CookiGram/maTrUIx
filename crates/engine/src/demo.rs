//! Données fictives du jalon 1 : deux salons, plusieurs auteurs, des fils.
//! Aucun serveur ni compte : tout est en mémoire.

use crate::{Engine, EventId, RoomId, Target, UserId};

pub const SALON_A: &str = "!salon-a:fictif";
pub const SALON_B: &str = "!salon-b:fictif";

fn user(id: &str) -> UserId {
    UserId(format!("@{id}:fictif"))
}

/// Crée le moteur fictif. Renvoie aussi l'identifiant de la question
/// qui recevra les réponses tardives (voir [`late_reply`]).
pub fn engine() -> (Engine, EventId) {
    let mut engine = Engine::new(user("moi"), "Moi");
    for (id, name) in [
        ("alice", "Alice Martin"),
        ("bob", "Bob Durand"),
        ("chloe", "Chloé Petit"),
    ] {
        engine.add_member(user(id), name);
    }
    let a = RoomId(SALON_A.into());
    let b = RoomId(SALON_B.into());
    engine.add_room(a.clone(), "Salon A · équipe");
    engine.add_room(b.clone(), "Salon B · exploitation");
    let _ = engine.set_topic(&a, "Coordination de l'équipe, points hebdomadaires");
    let _ = engine.set_topic(&b, "Supervision, maintenances et alertes");
    // Un appel en cours dans le salon A, pour voir l'affichage sans serveur.
    engine.set_call(&a, false, vec![user("alice"), user("chloe")]);

    let say =
        |engine: &mut Engine, room: &RoomId, who: &str, body: &str, root: Option<&EventId>| {
            engine.advance_clock(3);
            engine
                .receive(room, user(who), body, root)
                .expect("données fictives valides")
        };

    // Salon A : une question avec un fil, d'autres sujets, un fil déjà lu.
    say(
        &mut engine,
        &a,
        "alice",
        "Bonjour à tous, point d'équipe à 14 h comme d'habitude.",
        None,
    );
    let question = say(
        &mut engine,
        &a,
        "moi",
        "Quelqu'un sait si la migration du serveur de fichiers est prévue cette semaine ?",
        None,
    );
    say(
        &mut engine,
        &a,
        "bob",
        "Pas encore de date, je demande au prestataire.",
        Some(&question),
    );
    say(
        &mut engine,
        &a,
        "chloe",
        "Le ticket parle de jeudi, à confirmer.",
        Some(&question),
    );
    let deploy = say(
        &mut engine,
        &a,
        "chloe",
        "Nouvelle version du portail déployée en recette.",
        None,
    );
    say(
        &mut engine,
        &a,
        "alice",
        "Merci ! Je teste cet après-midi.",
        Some(&deploy),
    );
    say(
        &mut engine,
        &a,
        "bob",
        "Rappel : congés à poser avant vendredi.",
        None,
    );
    say(
        &mut engine,
        &a,
        "alice",
        "Quelqu'un a les accès au tableau de bord ?",
        None,
    );

    // Chloé est toujours en train d'écrire dans le salon A.
    engine.set_typing(&a, vec![UserId("@chloe:fictif".into())]);

    // Droits fictifs : j'administre le salon A, Bob y est modérateur.
    let levels = [
        (engine.me().clone(), 100),
        (UserId("@bob:fictif".into()), 50),
    ];
    engine.set_rights(&a, levels.into(), 0, true, true);

    // Tout ce qui précède est lu, sauf les deux derniers messages principaux.
    let ra = Target::Room(a.clone());
    let main: Vec<EventId> = engine
        .room(&a)
        .unwrap()
        .main()
        .iter()
        .map(|m| m.id.clone())
        .collect();
    engine.mark_read(&ra, &main[main.len() - 3]).unwrap();
    for root in [&question, &deploy] {
        let target = Target::Thread(a.clone(), root.clone());
        let last = engine
            .room(&a)
            .unwrap()
            .thread(root)
            .last()
            .unwrap()
            .id
            .clone();
        engine.mark_read(&target, &last).unwrap();
    }

    // Salon B : quelques messages non lus et un fil non lu.
    let alerte = say(
        &mut engine,
        &b,
        "bob",
        "Alerte disque à 85 % sur le serveur de sauvegarde.",
        None,
    );
    say(
        &mut engine,
        &b,
        "chloe",
        "Je purge les anciennes sauvegardes.",
        Some(&alerte),
    );
    say(
        &mut engine,
        &b,
        "alice",
        "Fenêtre de maintenance confirmée samedi 8 h.",
        None,
    );

    (engine, question)
}

/// Simule une réponse tardive dans le fil de la question du salon A.
pub fn late_reply(engine: &mut Engine, question: &EventId, n: u32) -> EventId {
    engine.advance_clock(17);
    let body = match n % 3 {
        0 => "Confirmé : migration jeudi soir, coupure de 20 h à 22 h.",
        1 => "Le prestataire demande de vider les dossiers temporaires avant.",
        _ => "Je relaie l'info à l'accueil.",
    };
    engine
        .receive(&RoomId(SALON_A.into()), user("bob"), body, Some(question))
        .expect("question fictive existante")
}

/// Simule un nouveau message dans la conversation principale d'un salon.
pub fn new_message(engine: &mut Engine, room: &RoomId, n: u32) -> EventId {
    engine.advance_clock(5);
    let body = format!("Message de démonstration n° {}.", n + 1);
    engine
        .receive(room, user("chloe"), &body, None)
        .expect("salon fictif existant")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etat_initial() {
        let (engine, question) = engine();
        let a = engine.room(&RoomId(SALON_A.into())).unwrap();
        assert_eq!(a.unread_main(), 2);
        assert_eq!(a.unread_in_thread(&question), 0);
        let b = engine.room(&RoomId(SALON_B.into())).unwrap();
        assert_eq!(b.unread_main(), 2);
        assert_eq!(b.unread_threads(), 1);
    }

    #[test]
    fn reponse_tardive_dans_le_fil() {
        let (mut engine, question) = engine();
        late_reply(&mut engine, &question, 0);
        let a = engine.room(&RoomId(SALON_A.into())).unwrap();
        assert_eq!(a.main_index(&question), Some(1));
        assert_eq!(a.unread_in_thread(&question), 1);
    }
}
