//! Moteur du client : salons, fils, lu/non-lu par salon et par fil, brouillons.
//!
//! Le moteur ne connaît ni le terminal ni Rex : toutes les vues (onglets Rex,
//! vue Web en V2) lisent le même état et passent par les mêmes commandes.
//! Au jalon 1, l'état est fictif et en mémoire (voir [`demo`]).

pub mod address;
pub mod demo;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub use address::{AddressError, EventId, RoomId, Target};

/// Identifiant d'un utilisateur (`@…` dans Matrix).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserId(pub String);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: EventId,
    pub sender: UserId,
    pub body: String,
    /// Heure d'envoi, en minutes depuis minuit (horloge fictive).
    pub minute: u32,
}

impl Message {
    pub fn time_label(&self) -> String {
        format!("{:02}:{:02}", (self.minute / 60) % 24, self.minute % 60)
    }
}

/// Un salon : la conversation principale et ses fils, chacun avec sa position de lecture.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Room {
    pub id: RoomId,
    pub name: String,
    /// Sujet du salon (peut être vide).
    pub topic: String,
    main: Vec<Message>,
    threads: HashMap<EventId, Vec<Message>>,
    /// Nombre de messages de la conversation principale déjà lus (préfixe).
    read_main: usize,
    /// Nombre de réponses déjà lues, par fil (préfixe).
    read_threads: HashMap<EventId, usize>,
}

impl Room {
    fn new(id: RoomId, name: String) -> Self {
        Room {
            id,
            name,
            topic: String::new(),
            main: Vec::new(),
            threads: HashMap::new(),
            read_main: 0,
            read_threads: HashMap::new(),
        }
    }

    /// Messages de la conversation principale, dans l'ordre chronologique.
    /// Un message parent de fil y reste à sa place, quelle que soit l'activité du fil.
    pub fn main(&self) -> &[Message] {
        &self.main
    }

    /// Réponses d'un fil (vide si le message n'a pas de fil).
    pub fn thread(&self, root: &EventId) -> &[Message] {
        self.threads.get(root).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn main_index(&self, id: &EventId) -> Option<usize> {
        self.main.iter().position(|m| &m.id == id)
    }

    /// Le message principal d'indice `index` a-t-il déjà été lu ?
    pub fn is_main_read(&self, index: usize) -> bool {
        index < self.read_main
    }

    /// La réponse d'indice `index` du fil `root` a-t-elle déjà été lue ?
    pub fn is_reply_read(&self, root: &EventId, index: usize) -> bool {
        index < self.read_threads.get(root).copied().unwrap_or(0)
    }

    /// Messages principaux non lus (hors messages envoyés par soi, comptés comme lus).
    pub fn unread_main(&self) -> usize {
        self.main.len().saturating_sub(self.read_main)
    }

    pub fn unread_in_thread(&self, root: &EventId) -> usize {
        self.thread(root)
            .len()
            .saturating_sub(self.read_threads.get(root).copied().unwrap_or(0))
    }

    /// Nombre de fils qui ont au moins une réponse non lue.
    pub fn unread_threads(&self) -> usize {
        self.threads
            .keys()
            .filter(|root| self.unread_in_thread(root) > 0)
            .count()
    }
}

/// Résumé d'un salon pour la liste des conversations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomSummary {
    pub id: RoomId,
    pub name: String,
    pub unread_main: usize,
    pub unread_threads: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum EngineError {
    UnknownRoom(RoomId),
    UnknownMessage(EventId),
    EmptyMessage,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::UnknownRoom(id) => write!(f, "salon inconnu : {}", id.0),
            EngineError::UnknownMessage(id) => write!(f, "message inconnu : {}", id.0),
            EngineError::EmptyMessage => f.write_str("message vide"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Commande d'une vue vers le moteur. Toute vue passe par elles, y compris à
/// travers la socket du moteur partagé.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    SetDraft { target: Target, text: String },
    Send { target: Target, body: String },
    MarkRead { target: Target, up_to: EventId },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Engine {
    me: UserId,
    display_names: HashMap<UserId, String>,
    rooms: Vec<Room>,
    drafts: HashMap<Target, String>,
    next_event: u64,
    minute: u32,
    revision: u64,
}

impl Engine {
    pub fn new(me: UserId, my_name: &str) -> Self {
        let mut display_names = HashMap::new();
        display_names.insert(me.clone(), my_name.to_owned());
        Engine {
            me,
            display_names,
            rooms: Vec::new(),
            drafts: HashMap::new(),
            next_event: 1,
            minute: 9 * 60,
            revision: 0,
        }
    }

    /// Applique une commande d'une vue.
    pub fn apply(&mut self, command: &Command) -> Result<(), EngineError> {
        match command {
            Command::SetDraft { target, text } => {
                self.set_draft(target, text.clone());
                Ok(())
            }
            Command::Send { target, body } => self.send(target, body).map(|_| ()),
            Command::MarkRead { target, up_to } => self.mark_read(target, up_to),
        }
    }

    /// Augmente à chaque changement d'état : une vue ne redessine que si elle change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn me(&self) -> &UserId {
        &self.me
    }

    pub fn add_member(&mut self, id: UserId, name: &str) {
        self.display_names.insert(id, name.to_owned());
        self.revision += 1;
    }

    pub fn display_name<'a>(&'a self, user: &'a UserId) -> &'a str {
        self.display_names
            .get(user)
            .map(String::as_str)
            .unwrap_or(&user.0)
    }

    pub fn add_room(&mut self, id: RoomId, name: &str) {
        self.rooms.push(Room::new(id, name.to_owned()));
        self.revision += 1;
    }

    pub fn set_topic(&mut self, id: &RoomId, topic: &str) -> Result<(), EngineError> {
        let room = self
            .rooms
            .iter_mut()
            .find(|r| &r.id == id)
            .ok_or_else(|| EngineError::UnknownRoom(id.clone()))?;
        room.topic = topic.to_owned();
        self.revision += 1;
        Ok(())
    }

    pub fn room(&self, id: &RoomId) -> Option<&Room> {
        self.rooms.iter().find(|r| &r.id == id)
    }

    fn room_mut(&mut self, id: &RoomId) -> Result<&mut Room, EngineError> {
        self.rooms
            .iter_mut()
            .find(|r| &r.id == id)
            .ok_or_else(|| EngineError::UnknownRoom(id.clone()))
    }

    pub fn rooms(&self) -> Vec<RoomSummary> {
        self.rooms
            .iter()
            .map(|r| RoomSummary {
                id: r.id.clone(),
                name: r.name.clone(),
                unread_main: r.unread_main(),
                unread_threads: r.unread_threads(),
            })
            .collect()
    }

    /// Avance l'horloge fictive.
    pub fn advance_clock(&mut self, minutes: u32) {
        self.minute += minutes;
    }

    /// Un message arrive (d'un autre membre, ou de soi depuis un autre appareil).
    /// Une réponse de fil ne touche pas à la conversation principale : le parent reste à sa place.
    pub fn receive(
        &mut self,
        room: &RoomId,
        sender: UserId,
        body: &str,
        thread_root: Option<&EventId>,
    ) -> Result<EventId, EngineError> {
        if body.trim().is_empty() {
            return Err(EngineError::EmptyMessage);
        }
        let id = EventId(format!("$ev{}", self.next_event));
        let mine = sender == self.me;
        let message = Message {
            id: id.clone(),
            sender,
            body: body.to_owned(),
            minute: self.minute,
        };
        let room = self.room_mut(room)?;
        match thread_root {
            None => {
                room.main.push(message);
                if mine {
                    room.read_main = room.main.len();
                }
            }
            Some(root) => {
                if room.main_index(root).is_none() {
                    return Err(EngineError::UnknownMessage(root.clone()));
                }
                let replies = room.threads.entry(root.clone()).or_default();
                replies.push(message);
                let len = replies.len();
                if mine {
                    room.read_threads.insert(root.clone(), len);
                }
            }
        }
        self.next_event += 1;
        self.minute += 1;
        self.revision += 1;
        Ok(id)
    }

    /// Envoie le texte à la cible (salon ou fil) et vide son brouillon.
    pub fn send(&mut self, target: &Target, body: &str) -> Result<EventId, EngineError> {
        let me = self.me.clone();
        let id = match target {
            Target::Room(room) => self.receive(room, me, body, None)?,
            Target::Thread(room, root) => self.receive(room, me, body, Some(root))?,
        };
        self.drafts.remove(target);
        Ok(id)
    }

    /// Marque comme lu jusqu'au message `up_to` inclus. La position de lecture n'avance que.
    pub fn mark_read(&mut self, target: &Target, up_to: &EventId) -> Result<(), EngineError> {
        let room = self.room_mut(target.room())?;
        let changed = match target {
            Target::Room(_) => {
                let index = room
                    .main_index(up_to)
                    .ok_or_else(|| EngineError::UnknownMessage(up_to.clone()))?;
                let before = room.read_main;
                room.read_main = room.read_main.max(index + 1);
                room.read_main != before
            }
            Target::Thread(_, root) => {
                let index = room
                    .thread(root)
                    .iter()
                    .position(|m| &m.id == up_to)
                    .ok_or_else(|| EngineError::UnknownMessage(up_to.clone()))?;
                let read = room.read_threads.entry(root.clone()).or_insert(0);
                let before = *read;
                *read = (*read).max(index + 1);
                *read != before
            }
        };
        if changed {
            self.revision += 1;
        }
        Ok(())
    }

    pub fn draft(&self, target: &Target) -> &str {
        self.drafts.get(target).map(String::as_str).unwrap_or("")
    }

    pub fn set_draft(&mut self, target: &Target, text: String) {
        if text.is_empty() {
            self.drafts.remove(target);
        } else {
            self.drafts.insert(target.clone(), text);
        }
        self.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Engine, RoomId, UserId) {
        let mut engine = Engine::new(UserId("@moi".into()), "Moi");
        let room = RoomId("!a".into());
        let alice = UserId("@alice".into());
        engine.add_room(room.clone(), "A");
        engine.add_member(alice.clone(), "Alice");
        (engine, room, alice)
    }

    #[test]
    fn une_reponse_tardive_laisse_le_parent_a_sa_place() {
        let (mut engine, room, alice) = setup();
        let question = engine
            .send(&Target::Room(room.clone()), "Question ?")
            .unwrap();
        engine
            .receive(&room, alice.clone(), "Autre sujet", None)
            .unwrap();
        engine
            .receive(&room, alice, "Réponse tardive", Some(&question))
            .unwrap();

        let r = engine.room(&room).unwrap();
        assert_eq!(r.main().len(), 2);
        assert_eq!(r.main()[0].id, question);
        assert_eq!(r.thread(&question).len(), 1);
        assert_eq!(r.unread_in_thread(&question), 1);
        assert_eq!(r.unread_threads(), 1);
        assert_eq!(r.unread_main(), 1);
    }

    #[test]
    fn mes_messages_comptent_comme_lus() {
        let (mut engine, room, _) = setup();
        let q = engine.send(&Target::Room(room.clone()), "Q").unwrap();
        engine
            .send(&Target::Thread(room.clone(), q.clone()), "R")
            .unwrap();
        let r = engine.room(&room).unwrap();
        assert_eq!(r.unread_main(), 0);
        assert_eq!(r.unread_in_thread(&q), 0);
    }

    #[test]
    fn la_lecture_n_avance_que() {
        let (mut engine, room, alice) = setup();
        let first = engine.receive(&room, alice.clone(), "1", None).unwrap();
        let second = engine.receive(&room, alice, "2", None).unwrap();
        let target = Target::Room(room.clone());
        engine.mark_read(&target, &second).unwrap();
        let rev = engine.revision();
        engine.mark_read(&target, &first).unwrap();
        assert_eq!(engine.room(&room).unwrap().unread_main(), 0);
        assert_eq!(
            engine.revision(),
            rev,
            "relire un message déjà lu ne change rien"
        );
    }

    #[test]
    fn brouillons_par_cible_et_vides_a_l_envoi() {
        let (mut engine, room, alice) = setup();
        let q = engine.receive(&room, alice, "Q", None).unwrap();
        let salon = Target::Room(room.clone());
        let fil = Target::Thread(room.clone(), q);
        engine.set_draft(&salon, "brouillon salon".into());
        engine.set_draft(&fil, "brouillon fil".into());
        assert_eq!(engine.draft(&salon), "brouillon salon");
        engine.send(&fil, "brouillon fil").unwrap();
        assert_eq!(engine.draft(&fil), "");
        assert_eq!(engine.draft(&salon), "brouillon salon");
    }

    #[test]
    fn erreurs() {
        let (mut engine, room, alice) = setup();
        assert_eq!(
            engine.receive(&room, alice.clone(), "  ", None),
            Err(EngineError::EmptyMessage)
        );
        let inconnu = EventId("$inconnu".into());
        assert_eq!(
            engine.receive(&room, alice, "x", Some(&inconnu)),
            Err(EngineError::UnknownMessage(inconnu))
        );
        let ailleurs = RoomId("!z".into());
        assert!(engine.send(&Target::Room(ailleurs), "x").is_err());
    }
}
