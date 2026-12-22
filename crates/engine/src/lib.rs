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
    /// Heure d'envoi, en minutes depuis minuit (heure locale).
    pub minute: u32,
    /// Envoyé depuis ce client, pas encore revenu du serveur (écho local).
    #[serde(default)]
    pub pending: bool,
    /// Refusé par le serveur : à renvoyer ou à abandonner.
    #[serde(default)]
    pub failed: bool,
    /// Réponse d'un fil dont le message parent n'est pas chargé : affichée dans
    /// la conversation, elle rejoint son fil quand le parent arrive.
    #[serde(default)]
    pub orphan_of: Option<EventId>,
    /// Date d'envoi en secondes depuis 1970 (0 : inconnue, données fictives).
    #[serde(default)]
    pub stamp: u64,
    /// Texte modifié par son auteur après l'envoi.
    #[serde(default)]
    pub edited: bool,
    /// Supprimé (le texte n'est plus disponible).
    #[serde(default)]
    pub redacted: bool,
    /// Me mentionne (ou mentionne tout le salon).
    #[serde(default)]
    pub mention: bool,
    /// Réactions, dans l'ordre d'arrivée de chaque emoji.
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    /// Pièce jointe (image, fichier…).
    #[serde(default)]
    pub attachment: Option<Attachment>,
    /// Réponse citée (hors fil) : le message auquel celui-ci répond.
    #[serde(default)]
    pub reply_to: Option<EventId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttachmentKind {
    Image,
    Video,
    Audio,
    File,
}

impl AttachmentKind {
    /// D'après l'extension d'un nom de fichier.
    pub fn of_name(name: &str) -> Self {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" => Self::Image,
            "mp4" | "m4v" | "mov" | "webm" => Self::Video,
            "mp3" | "m4a" | "ogg" | "oga" | "wav" => Self::Audio,
            _ => Self::File,
        }
    }
}

/// Types de fichiers qui s'ouvrent sans risque d'exécuter quoi que ce soit.
const SAFE_TO_OPEN: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "heic", "mp4", "m4v", "mov", "webm", "mp3", "m4a", "ogg",
    "oga", "wav", "pdf", "txt", "md", "log", "csv", "json", "docx", "xlsx", "pptx", "odt", "ods",
    "odp",
];

/// Ce fichier reçu peut-il être ouvert sans demander ? Tout type inconnu (ou
/// sans extension) demande confirmation.
pub fn safe_to_open(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| SAFE_TO_OPEN.contains(&ext.to_lowercase().as_str()))
}

impl Attachment {
    /// Fichier local en cours d'envoi.
    pub fn local(path: &str) -> Self {
        let name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_owned());
        let kind = AttachmentKind::of_name(&name);
        Self {
            kind,
            size: std::fs::metadata(path).ok().map(|m| m.len()),
            width: None,
            height: None,
            source: String::new(),
            preview: (kind == AttachmentKind::Image).then(|| path.to_owned()),
            animated: is_gif(&name),
            animation: is_gif(&name).then(|| path.to_owned()),
            name,
        }
    }
}

/// Pièce jointe d'un message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub kind: AttachmentKind,
    pub name: String,
    pub size: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Où la trouver sur le serveur (description Matrix, en JSON).
    pub source: String,
    /// Aperçu téléchargé (chemin local), une fois disponible.
    pub preview: Option<String>,
    /// GIF : peut s'animer quand le message est sélectionné.
    #[serde(default)]
    pub animated: bool,
    /// Fichier d'origine du GIF (chemin local), téléchargé à la demande :
    /// l'aperçu du serveur est une image fixe.
    #[serde(default)]
    pub animation: Option<String>,
}

pub fn is_gif(name: &str) -> bool {
    name.to_lowercase().ends_with(".gif")
}

/// Une réaction (un emoji) et ceux qui l'ont mise, avec l'événement de chacun
/// (pour pouvoir la retirer s'il est supprimé).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub key: String,
    pub by: Vec<(UserId, EventId)>,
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
    /// Mon niveau de pouvoir permet de supprimer les messages des autres
    /// (modération du salon).
    #[serde(default)]
    pub moderator: bool,
    main: Vec<Message>,
    threads: HashMap<EventId, Vec<Message>>,
    /// Nombre de messages de la conversation principale déjà lus (préfixe).
    read_main: usize,
    /// Nombre de réponses déjà lues, par fil (préfixe).
    read_threads: HashMap<EventId, usize>,
    /// Dernière activité (secondes depuis 1970), pour trier les salons.
    #[serde(default)]
    activity: u64,
    /// Rang du dernier message reçu ou envoyé, pour départager deux salons
    /// actifs dans la même seconde.
    #[serde(default)]
    recent: u64,
    /// Tout l'historique est chargé (début de la conversation atteint).
    #[serde(default)]
    pub history_complete: bool,
    /// Invitation en attente : nom de la personne qui invite.
    #[serde(default)]
    pub invite: Option<String>,
    /// Alertes coupées pour ce salon (réglage Matrix, partagé avec Element).
    #[serde(default)]
    pub muted: bool,
    /// Membres du salon (vide : inconnus, on se fie aux auteurs des messages).
    #[serde(default)]
    pub members: Vec<UserId>,
    /// Niveaux de pouvoir des membres, quand ils diffèrent de `default_level`.
    #[serde(default)]
    levels: HashMap<UserId, i64>,
    #[serde(default)]
    default_level: i64,
    /// Je peux changer le sujet du salon.
    #[serde(default)]
    pub can_topic: bool,
    /// Je peux changer les droits de membres.
    #[serde(default)]
    pub can_levels: bool,
    /// Message direct : la personne avec qui.
    #[serde(default)]
    pub direct: Option<UserId>,
    /// Salon vidéo (MSC3417) : on y entre par l'application d'appel.
    #[serde(default)]
    pub video: bool,
    /// Participants de l'appel en cours (MatrixRTC) ; vide : pas d'appel.
    #[serde(default)]
    pub call: Vec<UserId>,
    /// Personnes en train d'écrire (sans moi). Matrix ne dit pas dans quel fil.
    #[serde(default)]
    pub typing: Vec<UserId>,
}

impl Room {
    fn new(id: RoomId, name: String) -> Self {
        Room {
            id,
            name,
            topic: String::new(),
            moderator: false,
            main: Vec::new(),
            threads: HashMap::new(),
            read_main: 0,
            read_threads: HashMap::new(),
            typing: Vec::new(),
            history_complete: false,
            invite: None,
            muted: false,
            members: Vec::new(),
            levels: HashMap::new(),
            default_level: 0,
            can_topic: false,
            can_levels: false,
            direct: None,
            video: false,
            call: Vec::new(),
            activity: 0,
            recent: 0,
        }
    }

    /// Messages de la conversation principale, dans l'ordre chronologique.
    /// Un message parent de fil y reste à sa place, quelle que soit l'activité du fil.
    /// Niveau de pouvoir de cette personne (`i64::MAX` : créateur du salon,
    /// que personne ne peut rétrograder).
    pub fn level(&self, user: &UserId) -> i64 {
        self.levels.get(user).copied().unwrap_or(self.default_level)
    }

    /// `me` peut-il donner le niveau `level` à `user` ? Comme le serveur : il
    /// faut dépasser la personne, et ne pas donner plus que ce qu'on a.
    pub fn may_set_level(&self, me: &UserId, user: &UserId, level: i64) -> bool {
        let mine = self.level(me);
        self.can_levels && me != user && mine > self.level(user) && level <= mine
    }

    /// Range dans leur fil les réponses dont le parent est maintenant chargé.
    fn adopt_orphans(&mut self) {
        let mut i = 0;
        while i < self.main.len() {
            let root = self.main[i]
                .orphan_of
                .clone()
                .filter(|r| self.main_index(r).is_some());
            let Some(root) = root else {
                i += 1;
                continue;
            };
            let mut reply = self.main.remove(i);
            reply.orphan_of = None;
            let read = i < self.read_main;
            if read {
                self.read_main -= 1;
            }
            let replies = self.threads.entry(root.clone()).or_default();
            let at = replies
                .iter()
                .position(|m| m.stamp > reply.stamp)
                .unwrap_or(replies.len());
            replies.insert(at, reply);
            let seen = self.read_threads.entry(root).or_default();
            if read && at <= *seen {
                *seen += 1;
            }
        }
    }

    /// Identifiants de tous les messages chargés, fils compris.
    pub fn message_ids(&self) -> std::collections::HashSet<EventId> {
        self.main
            .iter()
            .chain(self.threads.values().flatten())
            .map(|m| m.id.clone())
            .collect()
    }

    /// Retire un message (envoi abandonné, ou doublon local). Vrai s'il y était.
    fn remove(&mut self, id: &EventId) -> bool {
        if let Some(i) = self.main.iter().position(|m| &m.id == id) {
            self.main.remove(i);
            if i < self.read_main {
                self.read_main -= 1;
            }
            return true;
        }
        for (root, replies) in &mut self.threads {
            if let Some(i) = replies.iter().position(|m| &m.id == id) {
                replies.remove(i);
                if let Some(read) = self.read_threads.get_mut(root)
                    && i < *read
                {
                    *read -= 1;
                }
                return true;
            }
        }
        false
    }

    fn find_mut(&mut self, id: &EventId) -> Option<&mut Message> {
        self.main
            .iter_mut()
            .chain(self.threads.values_mut().flatten())
            .find(|m| &m.id == id)
    }

    /// Un message de la conversation ou d'un fil.
    pub fn find(&self, id: &EventId) -> Option<&Message> {
        self.main
            .iter()
            .chain(self.threads.values().flatten())
            .find(|m| &m.id == id)
    }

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

    /// Messages non lus qui me mentionnent (conversation et fils).
    pub fn unread_mentions(&self) -> usize {
        let main = self.main[self.read_main.min(self.main.len())..]
            .iter()
            .filter(|m| m.mention)
            .count();
        let threads: usize = self
            .threads
            .iter()
            .map(|(root, replies)| {
                let read = self.read_threads.get(root).copied().unwrap_or(0);
                replies[read.min(replies.len())..]
                    .iter()
                    .filter(|m| m.mention)
                    .count()
            })
            .sum();
        main + threads
    }

    fn messages_mut(&mut self) -> impl Iterator<Item = &mut Message> {
        self.main
            .iter_mut()
            .chain(self.threads.values_mut().flatten())
    }
}

/// Un espace : groupe de salons (et d'autres espaces).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub id: RoomId,
    pub name: String,
    pub children: Vec<RoomId>,
}

/// Résumé d'un salon pour la liste des conversations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomSummary {
    pub id: RoomId,
    pub name: String,
    pub unread_main: usize,
    pub unread_threads: usize,
    /// Dernière activité (secondes depuis 1970 ; 0 : aucune connue).
    pub activity: u64,
    /// Rang du dernier message (départage deux activités égales).
    pub recent: u64,
    /// Mentions non lues.
    pub mentions: usize,
    /// Invitation en attente (nom de la personne qui invite).
    pub invite: Option<String>,
    /// Alertes coupées.
    pub muted: bool,
    /// Salon vidéo.
    pub video: bool,
    /// Nombre de participants à l'appel en cours (0 : pas d'appel).
    pub in_call: usize,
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
    SetDraft {
        target: Target,
        text: String,
    },
    Send {
        target: Target,
        body: String,
    },
    MarkRead {
        target: Target,
        up_to: EventId,
    },
    /// Clé (ou phrase) de récupération du chiffrement, pour le serveur
    /// seulement : le moteur ne la garde pas.
    Recover {
        key: Secret,
    },
    /// Réagir à un message (emoji).
    React {
        room: RoomId,
        target: EventId,
        key: String,
    },
    /// Retirer ma réaction `reaction` (événement) de ce message.
    Unreact {
        room: RoomId,
        reaction: EventId,
    },
    /// Remplacer le texte d'un de mes messages.
    Edit {
        room: RoomId,
        target: EventId,
        body: String,
    },
    /// Répondre à un message en le citant (hors fil), dans le salon.
    SendReply {
        room: RoomId,
        body: String,
        reply_to: EventId,
    },
    /// Ouvrir un message direct avec cette personne (créé s'il n'existe pas).
    OpenDirect {
        user: UserId,
    },
    /// Couper (ou rétablir) les alertes de ce salon.
    SetMuted {
        room: RoomId,
        muted: bool,
    },
    /// Accepter l'invitation dans ce salon.
    AcceptInvite {
        room: RoomId,
    },
    /// Refuser l'invitation dans ce salon.
    DeclineInvite {
        room: RoomId,
    },
    /// Charger des messages plus anciens (en remontant dans la conversation).
    LoadOlder {
        room: RoomId,
    },
    /// Vérifier cet appareil par emoji avec une autre de mes sessions.
    VerifyStart,
    /// Réponse à la comparaison : les emoji correspondent (ou non).
    VerifyAnswer {
        matches: bool,
    },
    /// Abandonner la vérification (ou fermer son résultat).
    VerifyCancel,
    /// Envoyer un fichier (chemin local) dans un salon ou un fil.
    SendFile {
        target: Target,
        path: String,
    },
    /// Enregistrer une pièce jointe dans Téléchargements, et l'ouvrir si `open`.
    Download {
        source: String,
        name: String,
        open: bool,
    },
    /// Charger la liste complète des membres et leurs droits.
    LoadMembers {
        room: RoomId,
    },
    /// Changer le sujet du salon.
    SetTopic {
        room: RoomId,
        topic: String,
    },
    /// Changer les droits d'un membre (niveau de pouvoir Matrix).
    SetLevel {
        room: RoomId,
        user: UserId,
        level: i64,
    },
    /// Télécharger l'original d'un GIF pour l'animer.
    Animate {
        room: RoomId,
        message: EventId,
    },
    /// Renvoyer un de mes messages en échec.
    Resend {
        room: RoomId,
        message: EventId,
    },
    /// Abandonner un de mes messages en échec : il n'a jamais été envoyé.
    Discard {
        room: RoomId,
        message: EventId,
    },
    /// Supprimer un message (le mien, ou celui d'un autre en modération).
    Delete {
        room: RoomId,
        target: EventId,
        author: UserId,
        reason: String,
    },
}

/// Préfixe des réactions locales, pas encore revenues du serveur.
pub const LOCAL_REACTION: &str = "~local";

/// Texte secret : jamais affiché par `Debug`, jamais gardé dans l'état.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// Vérification de l'appareil par comparaison d'emoji, en cours.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verify {
    /// Demande envoyée ou reçue : attendre l'autre session.
    Waiting,
    /// Comparer ces emoji (symbole, nom) avec ceux de l'autre session.
    Compare(Vec<(String, String)>),
    /// Confirmé ici, en attente de l'autre session.
    Confirmed,
    /// Terminée : l'appareil est vérifié.
    Done,
    /// Annulée, avec la raison.
    Cancelled(String),
}

/// Cet appareil peut-il lire les messages chiffrés ?
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Encryption {
    /// Pas encore connu (maquette, ou synchronisation en cours).
    #[default]
    Unknown,
    /// Appareil vérifié : clés de chiffrement et sauvegarde accessibles.
    Verified,
    /// Nouvel appareil non vérifié : les messages chiffrés restent illisibles.
    Unverified,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Engine {
    me: UserId,
    display_names: HashMap<UserId, String>,
    rooms: Vec<Room>,
    drafts: HashMap<Target, String>,
    /// Avatar en cache local (chemin d'une vignette), par personne ou salon.
    #[serde(default)]
    avatars: HashMap<String, String>,
    /// État de la liaison avec le serveur, à afficher (vide : tout va bien).
    #[serde(default)]
    notice: String,
    /// Le moteur vient de démarrer : les salons ne sont pas encore chargés.
    #[serde(default)]
    loading: bool,
    #[serde(default)]
    encryption: Encryption,
    #[serde(default)]
    verify: Option<Verify>,
    #[serde(default)]
    spaces: Vec<Space>,
    /// Compteur des messages reçus ou envoyés (voir `Room::recent`).
    #[serde(default)]
    activity_seq: u64,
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
            avatars: HashMap::new(),
            activity_seq: 0,
            notice: String::new(),
            loading: false,
            encryption: Encryption::Unknown,
            verify: None,
            spaces: Vec::new(),
            next_event: 1,
            minute: 9 * 60,
            revision: 0,
        }
    }

    /// Applique une commande et, pour un envoi, renvoie l'identifiant local du
    /// message affiché en attendant le serveur (voir [`Engine::confirm_sent`]
    /// et [`Engine::mark_failed`]).
    pub fn submit(&mut self, command: &Command) -> Result<Option<EventId>, EngineError> {
        match command {
            Command::Send { target, body } => self.send(target, body).map(Some),
            Command::SendFile { target, path } => self.send_file(target, path).map(Some),
            Command::SendReply {
                room,
                body,
                reply_to,
            } => {
                let id = self.send(&Target::Room(room.clone()), body)?;
                if let Some(m) = self.room_mut(room)?.find_mut(&id) {
                    m.reply_to = Some(reply_to.clone());
                }
                Ok(Some(id))
            }
            Command::Resend { room, message } => {
                match self.room_mut(room)?.find_mut(message) {
                    Some(m) if m.failed => {
                        m.failed = false;
                        m.pending = true;
                    }
                    _ => return Err(EngineError::UnknownMessage(message.clone())),
                }
                self.revision += 1;
                Ok(Some(message.clone()))
            }
            other => self.apply(other).map(|()| None),
        }
    }

    /// Le serveur a accepté l'envoi `local` : il porte désormais `id`.
    pub fn confirm_sent(&mut self, room: &RoomId, local: &EventId, id: &EventId) {
        let Ok(r) = self.room_mut(room) else { return };
        if local != id && r.find(id).is_some() {
            // La synchronisation l'a déjà apporté.
            if !r.remove(local) {
                return;
            }
        } else if let Some(m) = r.find_mut(local) {
            m.id = id.clone();
            m.pending = false;
            m.failed = false;
        } else {
            return;
        }
        self.rename_thread(room, local, id);
        self.revision += 1;
    }

    /// Le serveur a refusé l'envoi `local`.
    pub fn mark_failed(&mut self, room: &RoomId, local: &EventId) {
        if let Ok(r) = self.room_mut(room)
            && let Some(m) = r.find_mut(local)
        {
            m.pending = false;
            m.failed = true;
            self.revision += 1;
        }
    }

    /// Un fil ouvert sous un message encore local suit son nouvel identifiant.
    fn rename_thread(&mut self, room: &RoomId, old: &EventId, new: &EventId) {
        let Ok(r) = self.room_mut(room) else { return };
        if let Some(replies) = r.threads.remove(old) {
            r.threads.entry(new.clone()).or_default().extend(replies);
        }
        if let Some(read) = r.read_threads.remove(old) {
            r.read_threads.insert(new.clone(), read);
        }
        let old = Target::Thread(room.clone(), old.clone());
        if let Some(draft) = self.drafts.remove(&old) {
            self.drafts
                .insert(Target::Thread(room.clone(), new.clone()), draft);
        }
    }

    /// Messages manqués (synchronisation incomplète après une absence),
    /// du plus ancien au plus récent : insérés avant le premier de `before`
    /// présent dans la conversation, non lus. Renvoie le nombre ajouté.
    pub fn insert_missing(
        &mut self,
        room: &RoomId,
        missing: Vec<(Message, Option<EventId>)>,
        before: &[EventId],
    ) -> usize {
        let Ok(room) = self.room_mut(room) else {
            return 0;
        };
        let mut at = before
            .iter()
            .find_map(|id| room.main_index(id))
            .unwrap_or(room.main.len());
        let mut added = 0;
        for (mut message, root) in missing {
            if room.find(&message.id).is_some() {
                continue;
            }
            added += 1;
            message.orphan_of = root.clone().filter(|r| room.main_index(r).is_none());
            match root.filter(|r| room.main_index(r).is_some()) {
                Some(root) => {
                    let replies = room.threads.entry(root.clone()).or_default();
                    let index = replies
                        .iter()
                        .position(|m| m.stamp > message.stamp)
                        .unwrap_or(replies.len());
                    replies.insert(index, message);
                    if let Some(read) = room.read_threads.get_mut(&root)
                        && index < *read
                    {
                        *read += 1;
                    }
                }
                None => {
                    room.main.insert(at, message);
                    if at < room.read_main {
                        room.read_main += 1;
                    }
                    at += 1;
                }
            }
        }
        room.adopt_orphans();
        if added > 0 {
            self.revision += 1;
        }
        added
    }

    /// Applique une commande d'une vue.
    pub fn apply(&mut self, command: &Command) -> Result<(), EngineError> {
        match command {
            Command::SetDraft { target, text } => {
                self.set_draft(target, text.clone());
                Ok(())
            }
            Command::Send { .. }
            | Command::SendFile { .. }
            | Command::SendReply { .. }
            | Command::Resend { .. } => self.submit(command).map(|_| ()),
            Command::Discard { room, message } => {
                if self
                    .room(room)
                    .and_then(|r| r.find(message))
                    .is_some_and(|m| m.failed)
                    && self.room_mut(room)?.remove(message)
                {
                    self.revision += 1;
                }
                Ok(())
            }
            Command::MarkRead { target, up_to } => self.mark_read(target, up_to),
            Command::Recover { .. } | Command::LoadMembers { .. } | Command::Animate { .. } => {
                Ok(())
            }
            Command::SetTopic { room, topic } => {
                self.room_mut(room)?.topic = topic.clone();
                self.revision += 1;
                Ok(())
            }
            Command::SetLevel { room, user, level } => {
                self.room_mut(room)?.levels.insert(user.clone(), *level);
                self.revision += 1;
                Ok(())
            }
            Command::React { room, target, key } => {
                let me = self.me.clone();
                let local = EventId(format!("{LOCAL_REACTION}{}", self.next_event));
                self.next_event += 1;
                self.react(room, target, key, me, local);
                Ok(())
            }
            Command::Unreact { room, reaction } => {
                self.redact(room, reaction);
                Ok(())
            }
            Command::Edit { room, target, body } => {
                if self.edit(room, target, body) {
                    Ok(())
                } else {
                    Err(EngineError::UnknownMessage(target.clone()))
                }
            }
            Command::Download { .. } => Ok(()),
            // En maquette, le salon direct est créé sur place ; en réel, par
            // le serveur (il arrive avec la synchronisation).
            Command::OpenDirect { user } => {
                if self.direct_room(user).is_none()
                    && self.rooms.iter().all(|r| r.id.0.ends_with(":fictif"))
                {
                    let name = self.display_name(user).to_owned();
                    let id = RoomId(format!("!direct-{}:fictif", user.0.trim_start_matches('@')));
                    let mut room = Room::new(id, name);
                    room.history_complete = true;
                    room.members = vec![self.me.clone(), user.clone()];
                    room.direct = Some(user.clone());
                    self.rooms.push(room);
                    self.revision += 1;
                }
                Ok(())
            }
            Command::SetMuted { room, muted } => {
                self.set_muted(room, *muted);
                Ok(())
            }
            // Le serveur confirme en arrière-plan ; la liste suit tout de suite.
            Command::AcceptInvite { room } => {
                let name = self.room(room).map(|r| r.name.clone()).unwrap_or_default();
                self.set_invite(room, &name, None);
                Ok(())
            }
            Command::DeclineInvite { room } => {
                self.remove_room(room);
                Ok(())
            }
            // La maquette n'a pas d'historique plus ancien.
            Command::LoadOlder { room } => {
                if room.0.ends_with(":fictif")
                    && let Ok(room) = self.room_mut(room)
                    && !room.history_complete
                {
                    room.history_complete = true;
                    self.revision += 1;
                }
                Ok(())
            }
            Command::VerifyStart => {
                self.set_verify(Some(Verify::Waiting));
                Ok(())
            }
            Command::VerifyAnswer { matches: true } => {
                self.set_verify(Some(Verify::Confirmed));
                Ok(())
            }
            Command::VerifyAnswer { matches: false } | Command::VerifyCancel => {
                self.set_verify(None);
                Ok(())
            }
            Command::Delete { room, target, .. } => {
                self.redact(room, target);
                Ok(())
            }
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

    /// Avatar d'une personne (`@…`) ou d'un salon (`!…`) : chemin d'une vignette.
    pub fn avatar(&self, key: &str) -> Option<&str> {
        self.avatars.get(key).map(String::as_str)
    }

    /// État de la liaison avec le serveur (« Synchronisation… », erreur) ;
    /// vide quand tout va bien.
    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn set_loading(&mut self, loading: bool) {
        if self.loading != loading {
            self.loading = loading;
            self.revision += 1;
        }
    }

    pub fn notice(&self) -> &str {
        &self.notice
    }

    pub fn encryption(&self) -> Encryption {
        self.encryption
    }

    pub fn verify(&self) -> Option<&Verify> {
        self.verify.as_ref()
    }

    pub fn set_verify(&mut self, verify: Option<Verify>) {
        if self.verify != verify {
            self.verify = verify;
            self.revision += 1;
        }
    }

    pub fn set_encryption(&mut self, encryption: Encryption) {
        if self.encryption != encryption {
            self.encryption = encryption;
            self.revision += 1;
        }
    }

    pub fn set_notice(&mut self, notice: &str) {
        if self.notice != notice {
            self.notice = notice.to_owned();
            self.revision += 1;
        }
    }

    pub fn set_avatar(&mut self, key: &str, path: &str) {
        if self.avatars.get(key).map(String::as_str) != Some(path) {
            self.avatars.insert(key.to_owned(), path.to_owned());
            self.revision += 1;
        }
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
                activity: r.activity,
                recent: r.recent,
                mentions: r.unread_mentions(),
                invite: r.invite.clone(),
                muted: r.muted,
                video: r.video,
                in_call: r.call.len(),
            })
            .collect()
    }

    /// Invitation dans un salon (créé s'il est inconnu) ; `None` : rejoint.
    pub fn set_invite(&mut self, id: &RoomId, name: &str, inviter: Option<&str>) {
        if !self.rooms.iter().any(|r| &r.id == id) {
            if inviter.is_none() {
                return;
            }
            self.rooms.push(Room::new(id.clone(), name.to_owned()));
        }
        if let Ok(room) = self.room_mut(id) {
            let invite = inviter.map(str::to_owned);
            if room.invite != invite {
                room.invite = invite;
                self.revision += 1;
            }
        }
    }

    /// Salon quitté (ou invitation refusée) : retiré de la liste.
    pub fn remove_room(&mut self, id: &RoomId) {
        let before = self.rooms.len();
        self.rooms.retain(|r| &r.id != id);
        if self.rooms.len() != before {
            self.revision += 1;
        }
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
            pending: false,
            failed: false,
            orphan_of: None,
            stamp: now_secs(),
            edited: false,
            redacted: false,
            mention: false,
            reactions: Vec::new(),
            reply_to: None,
            attachment: None,
        };
        self.activity_seq += 1;
        let seq = self.activity_seq;
        let room = self.room_mut(room)?;
        room.activity = room.activity.max(message.stamp);
        room.recent = seq;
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

    /// Envoie le texte à la cible (salon ou fil) et vide son brouillon. Le
    /// message reste « en attente » jusqu'à son retour par le serveur.
    pub fn send(&mut self, target: &Target, body: &str) -> Result<EventId, EngineError> {
        let me = self.me.clone();
        let id = match target {
            Target::Room(room) => self.receive(room, me, body, None)?,
            Target::Thread(room, root) => self.receive(room, me, body, Some(root))?,
        };
        if let Ok(room) = self.room_mut(target.room())
            && let Some(m) = room.find_mut(&id)
        {
            m.pending = true;
        }
        self.drafts.remove(target);
        Ok(id)
    }

    /// Écho local d'un fichier envoyé : message sans texte avec sa pièce
    /// jointe (une image s'affiche tout de suite depuis le fichier local).
    pub fn send_file(&mut self, target: &Target, path: &str) -> Result<EventId, EngineError> {
        let me = self.me.clone();
        let root = match target {
            Target::Room(_) => None,
            Target::Thread(_, root) => Some(root),
        };
        let attachment = Attachment::local(path);
        let id = self.receive(target.room(), me, &attachment.name, root)?;
        if let Ok(room) = self.room_mut(target.room())
            && let Some(m) = room.find_mut(&id)
        {
            m.body.clear();
            m.pending = true;
            m.attachment = Some(attachment);
        }
        self.revision += 1;
        Ok(id)
    }

    /// Identité du compte connecté (remplace celle de départ).
    pub fn set_me(&mut self, me: UserId, name: &str) {
        self.display_names.insert(me.clone(), name.to_owned());
        self.me = me;
        self.revision += 1;
    }

    /// Crée le salon s'il n'existe pas, sinon met à jour son nom et son sujet.
    pub fn upsert_room(&mut self, id: RoomId, name: &str, topic: &str) {
        match self.rooms.iter_mut().find(|r| r.id == id) {
            Some(room) => {
                if room.name == name && room.topic == topic {
                    return;
                }
                room.name = name.to_owned();
                room.topic = topic.to_owned();
            }
            None => {
                let mut room = Room::new(id, name.to_owned());
                room.topic = topic.to_owned();
                self.rooms.push(room);
            }
        }
        self.revision += 1;
    }

    /// Aperçu téléchargé d'une pièce jointe.
    pub fn set_preview(&mut self, room: &RoomId, id: &EventId, path: &str) {
        if let Ok(room) = self.room_mut(room)
            && let Some(message) = room.find_mut(id)
            && let Some(attachment) = &mut message.attachment
            && attachment.preview.as_deref() != Some(path)
        {
            attachment.preview = Some(path.to_owned());
            self.revision += 1;
        }
    }

    /// Original d'un GIF téléchargé.
    pub fn set_animation(&mut self, room: &RoomId, id: &EventId, path: &str) {
        if let Ok(room) = self.room_mut(room)
            && let Some(message) = room.find_mut(id)
            && let Some(attachment) = &mut message.attachment
            && attachment.animation.as_deref() != Some(path)
        {
            attachment.animation = Some(path.to_owned());
            self.revision += 1;
        }
    }

    /// Messages plus anciens que ceux connus (historique remonté), dans
    /// l'ordre chronologique : insérés au début, déjà lus. Une réponse dont la
    /// racine est connue (ou dans ce lot) va au début de son fil. Renvoie le
    /// nombre de messages ajoutés.
    pub fn prepend_history(
        &mut self,
        room: &RoomId,
        older: Vec<(Message, Option<EventId>)>,
        complete: bool,
    ) -> usize {
        let Ok(room) = self.room_mut(room) else {
            return 0;
        };
        let mut main = Vec::new();
        let mut replies: Vec<(EventId, Message)> = Vec::new();
        for (mut message, root) in older {
            if room.find(&message.id).is_some() || main.iter().any(|m: &Message| m.id == message.id)
            {
                continue;
            }
            match root {
                Some(root)
                    if room.main_index(&root).is_some()
                        || main.iter().any(|m: &Message| m.id == root) =>
                {
                    replies.push((root, message));
                }
                root => {
                    message.orphan_of = root;
                    main.push(message);
                }
            }
        }
        let added = main.len() + replies.len();
        room.read_main += main.len();
        main.append(&mut room.main);
        room.main = main;
        let mut by_thread: HashMap<EventId, Vec<Message>> = HashMap::new();
        for (root, message) in replies {
            by_thread.entry(root).or_default().push(message);
        }
        for (root, mut batch) in by_thread {
            let existing = room.threads.remove(&root).unwrap_or_default();
            let read = room.read_threads.get(&root).copied().unwrap_or(0);
            room.read_threads.insert(root.clone(), read + batch.len());
            batch.extend(existing);
            room.threads.insert(root, batch);
        }
        room.adopt_orphans();
        let changed = added > 0 || room.history_complete != complete;
        room.history_complete = complete;
        if changed {
            self.revision += 1;
        }
        added
    }

    /// Droit de supprimer les messages des autres dans ce salon.
    /// Membres d'un salon, et la personne si c'est un message direct.
    pub fn set_members(&mut self, room: &RoomId, members: Vec<UserId>, direct: Option<UserId>) {
        if let Ok(room) = self.room_mut(room)
            && (room.members != members || room.direct != direct)
        {
            room.members = members;
            room.direct = direct;
            self.revision += 1;
        }
    }

    /// Salon de message direct avec cette personne, s'il existe.
    pub fn direct_room(&self, user: &UserId) -> Option<&RoomId> {
        self.rooms
            .iter()
            .find(|r| r.direct.as_ref() == Some(user) && r.invite.is_none())
            .map(|r| &r.id)
    }

    /// Salon vidéo, et participants de l'appel en cours.
    pub fn set_call(&mut self, room: &RoomId, video: bool, call: Vec<UserId>) {
        if let Ok(room) = self.room_mut(room)
            && (room.video != video || room.call != call)
        {
            room.video = video;
            room.call = call;
            self.revision += 1;
        }
    }

    /// Qui écrit en ce moment dans ce salon (remplace la liste précédente).
    pub fn set_typing(&mut self, room: &RoomId, mut typing: Vec<UserId>) {
        let me = self.me.clone();
        typing.retain(|user| *user != me);
        if let Ok(room) = self.room_mut(room)
            && room.typing != typing
        {
            room.typing = typing;
            self.revision += 1;
        }
    }

    /// Connexion perdue : on ne sait plus qui écrit.
    pub fn clear_typing(&mut self) {
        for room in &mut self.rooms {
            if !room.typing.is_empty() {
                room.typing.clear();
                self.revision += 1;
            }
        }
    }

    /// « Alice écrit… », vide si personne n'écrit. `short` : prénoms seulement.
    pub fn typing_label(&self, room: &RoomId, short: bool) -> String {
        let Some(room) = self.room(room) else {
            return String::new();
        };
        let name = |user: &UserId| {
            let name = self.display_name(user);
            let first = name.split_whitespace().next().unwrap_or(name);
            if short { first } else { name }.to_owned()
        };
        match room.typing.as_slice() {
            [] => String::new(),
            [a] => format!("{} écrit…", name(a)),
            [a, b] => format!("{} et {} écrivent…", name(a), name(b)),
            many => format!("{} personnes écrivent…", many.len()),
        }
    }

    pub fn set_muted(&mut self, room: &RoomId, muted: bool) {
        if let Ok(room) = self.room_mut(room)
            && room.muted != muted
        {
            room.muted = muted;
            self.revision += 1;
        }
    }

    /// Droits dans ce salon : niveaux des membres et ce que je peux changer.
    pub fn set_rights(
        &mut self,
        room: &RoomId,
        levels: HashMap<UserId, i64>,
        default_level: i64,
        can_topic: bool,
        can_levels: bool,
    ) {
        if let Ok(room) = self.room_mut(room)
            && (room.levels != levels
                || room.default_level != default_level
                || room.can_topic != can_topic
                || room.can_levels != can_levels)
        {
            room.levels = levels;
            room.default_level = default_level;
            room.can_topic = can_topic;
            room.can_levels = can_levels;
            self.revision += 1;
        }
    }

    pub fn set_moderator(&mut self, room: &RoomId, moderator: bool) {
        if let Ok(room) = self.room_mut(room)
            && room.moderator != moderator
        {
            room.moderator = moderator;
            self.revision += 1;
        }
    }

    /// Un événement venu du serveur, avec son identifiant et son heure. Ignoré
    /// s'il est déjà connu ; s'il est à soi, il remplace l'écho local du même
    /// texte. Une réponse dont la racine n'est pas chargée va dans la
    /// conversation principale.
    pub fn receive_event(
        &mut self,
        room: &RoomId,
        mut event: Message,
        thread_root: Option<&EventId>,
    ) -> Result<(), EngineError> {
        let me = self.me.clone();
        self.activity_seq += 1;
        let seq = self.activity_seq;
        let room_id = room.clone();
        let room = self.room_mut(room)?;
        if let Some(known) = room.find_mut(&event.id) {
            // Mon fichier, confirmé avant son retour : la version du serveur
            // dit où le télécharger.
            if let (Some(mine), Some(theirs)) = (&known.attachment, &event.attachment)
                && mine.source.is_empty()
                && !theirs.source.is_empty()
            {
                known.attachment = event.attachment.clone();
                known.body = event.body.clone();
                self.revision += 1;
                return Ok(());
            }
            // Déjà là : seul son texte peut changer (message déchiffré après
            // récupération des clés).
            if known.body != event.body && !known.pending {
                known.body = event.body;
                self.revision += 1;
            }
            return Ok(());
        }
        let root = thread_root.filter(|r| room.main_index(r).is_some());
        if root.is_none() {
            event.orphan_of = thread_root.cloned();
        }
        let mine = event.sender == me;
        // Son message est là : elle n'est plus en train de l'écrire.
        room.typing.retain(|user| *user != event.sender);
        room.activity = room.activity.max(event.stamp);
        room.recent = seq;
        {
            let list = match root {
                None => &mut room.main,
                Some(r) => room.threads.entry(r.clone()).or_default(),
            };
            if mine
                && let Some(echo) = list.iter_mut().find(|m| {
                    m.pending
                        && m.body == event.body
                        && m.attachment.as_ref().map(|a| &a.name)
                            == event.attachment.as_ref().map(|a| &a.name)
                })
            {
                let local = std::mem::replace(&mut echo.id, event.id.clone());
                echo.minute = event.minute;
                echo.pending = false;
                echo.attachment = event.attachment;
                self.rename_thread(&room_id, &local, &event.id);
                self.revision += 1;
                return Ok(());
            }
        }
        match root {
            None => {
                room.main.push(event);
                if mine {
                    room.read_main = room.main.len();
                }
                room.adopt_orphans();
            }
            Some(r) => {
                let replies = room.threads.entry(r.clone()).or_default();
                replies.push(event);
                let len = replies.len();
                if mine {
                    room.read_threads.insert(r.clone(), len);
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    /// Texte modifié par son auteur. Faux si le message n'est pas connu.
    pub fn edit(&mut self, room: &RoomId, id: &EventId, body: &str) -> bool {
        let Ok(room) = self.room_mut(room) else {
            return false;
        };
        let Some(message) = room.find_mut(id) else {
            return false;
        };
        if message.body == body && message.edited {
            return true;
        }
        message.body = body.to_owned();
        message.edited = true;
        self.revision += 1;
        true
    }

    /// Ajoute une réaction (ignorée si déjà connue ou si le message est absent).
    pub fn react(
        &mut self,
        room: &RoomId,
        target: &EventId,
        key: &str,
        sender: UserId,
        reaction: EventId,
    ) {
        let Ok(room) = self.room_mut(room) else {
            return;
        };
        let Some(message) = room.find_mut(target) else {
            return;
        };
        if message
            .reactions
            .iter()
            .any(|r| r.by.iter().any(|(_, id)| *id == reaction))
        {
            return;
        }
        match message.reactions.iter_mut().find(|r| r.key == key) {
            // Même personne, même emoji : un seul. L'écho du serveur remplace
            // la réaction locale (son identifiant devient le vrai).
            Some(r) => match r.by.iter_mut().find(|(who, _)| *who == sender) {
                Some((_, id)) => {
                    if id.0.starts_with(LOCAL_REACTION) && !reaction.0.starts_with(LOCAL_REACTION) {
                        *id = reaction;
                    } else {
                        return;
                    }
                }
                None => r.by.push((sender, reaction)),
            },
            None => message.reactions.push(Reaction {
                key: key.to_owned(),
                by: vec![(sender, reaction)],
            }),
        }
        self.revision += 1;
    }

    /// Suppression : d'un message (son texte disparaît) ou d'une réaction.
    pub fn redact(&mut self, room: &RoomId, id: &EventId) {
        let Ok(room) = self.room_mut(room) else {
            return;
        };
        let mut changed = false;
        for message in room.messages_mut() {
            if &message.id == id && !message.redacted {
                message.redacted = true;
                message.body = "Message supprimé".to_owned();
                message.reactions.clear();
                changed = true;
            }
            for reaction in &mut message.reactions {
                let before = reaction.by.len();
                reaction.by.retain(|(_, r)| r != id);
                changed |= reaction.by.len() != before;
            }
            message.reactions.retain(|r| !r.by.is_empty());
        }
        if changed {
            self.revision += 1;
        }
    }

    /// Positions de lecture venues du serveur (accusés de lecture, partagés
    /// avec les autres clients). `main` : dernier message lu de la conversation ;
    /// `threads` : dernier lu de chaque fil. Au chargement (`initial`), ce qui
    /// n'a pas d'accusé connu est considéré comme lu.
    pub fn apply_receipts(
        &mut self,
        room_id: &RoomId,
        main: Option<&EventId>,
        threads: &[(EventId, Option<EventId>)],
        initial: bool,
    ) {
        let found_main =
            main.is_some_and(|id| self.mark_read(&Target::Room(room_id.clone()), id).is_ok());
        if initial
            && !found_main
            && let Ok(room) = self.room_mut(room_id)
        {
            room.read_main = room.main.len();
        }
        for (root, last) in threads {
            let target = Target::Thread(room_id.clone(), root.clone());
            let found = last
                .as_ref()
                .is_some_and(|id| self.mark_read(&target, id).is_ok());
            if initial
                && !found
                && let Ok(room) = self.room_mut(room_id)
            {
                let len = room.thread(root).len();
                room.read_threads.insert(root.clone(), len);
            }
        }
        self.revision += 1;
    }

    pub fn spaces(&self) -> &[Space] {
        &self.spaces
    }

    pub fn upsert_space(&mut self, id: RoomId, name: &str, children: Vec<RoomId>) {
        let space = Space {
            id: id.clone(),
            name: name.to_owned(),
            children,
        };
        match self.spaces.iter_mut().find(|s| s.id == id) {
            Some(existing) if *existing == space => return,
            Some(existing) => *existing = space,
            None => self.spaces.push(space),
        }
        self.spaces.sort_by_key(|s| s.name.to_lowercase());
        self.revision += 1;
    }

    /// Salons d'un espace, sous-espaces compris.
    pub fn space_rooms(&self, space: &RoomId) -> std::collections::HashSet<RoomId> {
        let mut rooms = std::collections::HashSet::new();
        let mut seen = std::collections::HashSet::new();
        let mut todo = vec![space.clone()];
        while let Some(id) = todo.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(s) = self.spaces.iter().find(|s| s.id == id) {
                todo.extend(s.children.iter().cloned());
            } else {
                rooms.insert(id);
            }
        }
        rooms
    }

    /// Tout le salon est lu (historique chargé au démarrage).
    pub fn mark_room_read(&mut self, room: &RoomId) -> Result<(), EngineError> {
        let room = self.room_mut(room)?;
        room.read_main = room.main.len();
        let counts: Vec<(EventId, usize)> = room
            .threads
            .iter()
            .map(|(k, v)| (k.clone(), v.len()))
            .collect();
        room.read_threads.extend(counts);
        self.revision += 1;
        Ok(())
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

/// Heure actuelle en secondes depuis 1970.
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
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

    #[test]
    fn evenements_du_serveur() {
        let me = UserId("@moi:test".into());
        let mut e = Engine::new(me.clone(), "Moi");
        let room = RoomId("!r:test".into());
        e.upsert_room(room.clone(), "Salon", "Sujet");
        let msg = |id: &str, who: &UserId, body: &str| Message {
            id: EventId(id.into()),
            sender: who.clone(),
            body: body.into(),
            minute: 600,
            pending: false,
            failed: false,
            orphan_of: None,
            stamp: 0,
            edited: false,
            redacted: false,
            mention: false,
            reactions: Vec::new(),
            reply_to: None,
            attachment: None,
        };
        let bob = UserId("@bob:test".into());
        e.receive_event(&room, msg("$a", &bob, "racine"), None)
            .unwrap();
        // Doublon ignoré.
        e.receive_event(&room, msg("$a", &bob, "racine"), None)
            .unwrap();
        assert_eq!(e.room(&room).unwrap().main().len(), 1);
        // Le même message, déchiffré plus tard : son texte est remplacé.
        e.receive_event(&room, msg("$a", &bob, "racine (déchiffrée)"), None)
            .unwrap();
        assert_eq!(e.room(&room).unwrap().main().len(), 1);
        assert_eq!(e.room(&room).unwrap().main()[0].body, "racine (déchiffrée)");
        e.receive_event(&room, msg("$a", &bob, "racine"), None)
            .unwrap();
        // Réponse dont la racine n'est pas chargée : dans la conversation principale.
        e.receive_event(
            &room,
            msg("$b", &bob, "orpheline"),
            Some(&EventId("$x".into())),
        )
        .unwrap();
        assert_eq!(e.room(&room).unwrap().main().len(), 2);
        // Écho local remplacé par l'événement du serveur, sans doublon.
        let target = Target::Thread(room.clone(), EventId("$a".into()));
        e.send(&target, "ma réponse").unwrap();
        assert!(e.room(&room).unwrap().thread(&EventId("$a".into()))[0].pending);
        e.receive_event(
            &room,
            msg("$c", &me, "ma réponse"),
            Some(&EventId("$a".into())),
        )
        .unwrap();
        let thread = e.room(&room).unwrap().thread(&EventId("$a".into()));
        assert_eq!(thread.len(), 1);
        assert_eq!(thread[0].id, EventId("$c".into()));
        assert!(!thread[0].pending);
    }

    #[test]
    fn la_cle_de_recuperation_ne_s_affiche_ni_ne_se_garde() {
        let command = Command::Recover {
            key: Secret("EsTj abcd efgh".into()),
        };
        assert!(!format!("{command:?}").contains("EsTj"));
        let mut e = Engine::new(UserId("@moi:test".into()), "Moi");
        let before = serde_json::to_string(&e).unwrap();
        e.apply(&command).unwrap();
        assert_eq!(serde_json::to_string(&e).unwrap(), before);
    }

    #[test]
    fn modifications_reactions_suppressions_mentions() {
        let me = UserId("@moi:test".into());
        let mut e = Engine::new(me.clone(), "Moi");
        let room = RoomId("!r:test".into());
        e.upsert_room(room.clone(), "Salon", "");
        let bob = UserId("@bob:test".into());
        let mut m = Message {
            id: EventId("$a".into()),
            sender: bob.clone(),
            body: "salut".into(),
            minute: 0,
            pending: false,
            failed: false,
            orphan_of: None,
            stamp: 0,
            edited: false,
            redacted: false,
            mention: true,
            reactions: Vec::new(),
            reply_to: None,
            attachment: None,
        };
        e.receive_event(&room, m.clone(), None).unwrap();
        assert_eq!(e.rooms()[0].mentions, 1);
        assert!(e.edit(&room, &EventId("$a".into()), "salut à tous"));
        let msg = &e.room(&room).unwrap().main()[0];
        assert!(msg.edited && msg.body == "salut à tous");

        e.react(
            &room,
            &EventId("$a".into()),
            "👍",
            bob.clone(),
            EventId("$r1".into()),
        );
        e.react(
            &room,
            &EventId("$a".into()),
            "👍",
            me.clone(),
            EventId("$r2".into()),
        );
        e.react(
            &room,
            &EventId("$a".into()),
            "👍",
            me.clone(),
            EventId("$r2".into()),
        );
        assert_eq!(e.room(&room).unwrap().main()[0].reactions[0].by.len(), 2);
        // Ma réaction locale, puis son écho du serveur : une seule, au vrai identifiant.
        e.apply(&Command::React {
            room: room.clone(),
            target: EventId("$a".into()),
            key: "🎉".into(),
        })
        .unwrap();
        e.react(
            &room,
            &EventId("$a".into()),
            "🎉",
            me.clone(),
            EventId("$r3".into()),
        );
        let party = &e.room(&room).unwrap().main()[0].reactions[1];
        assert_eq!(party.by, vec![(me.clone(), EventId("$r3".into()))]);
        e.apply(&Command::Unreact {
            room: room.clone(),
            reaction: EventId("$r3".into()),
        })
        .unwrap();
        assert_eq!(e.room(&room).unwrap().main()[0].reactions.len(), 1);
        // Fichier envoyé : écho local, puis écho du serveur (même nom) qui le
        // remplace, avec sa source.
        let echo = e
            .send_file(&Target::Room(room.clone()), "/nulle/part/plan.pdf")
            .unwrap();
        let mut server = Message {
            id: EventId("$f1".into()),
            sender: me.clone(),
            body: String::new(),
            minute: 0,
            pending: false,
            failed: false,
            orphan_of: None,
            stamp: 0,
            edited: false,
            redacted: false,
            mention: false,
            reactions: Vec::new(),
            reply_to: None,
            attachment: Some(Attachment::local("/nulle/part/plan.pdf")),
        };
        server.attachment.as_mut().unwrap().source = "{}".into();
        e.receive_event(&room, server, None).unwrap();
        let main = e.room(&room).unwrap().main();
        assert!(main.iter().all(|m| m.id != echo));
        let sent = main.iter().find(|m| m.id.0 == "$f1").unwrap();
        assert_eq!(sent.attachment.as_ref().unwrap().name, "plan.pdf");
        assert!(!sent.pending);
        e.redact(&room, &EventId("$r1".into()));
        assert_eq!(e.room(&room).unwrap().main()[0].reactions[0].by.len(), 1);

        // Accusé de lecture venu d'un autre client : la mention est lue.
        e.apply_receipts(&room, Some(&EventId("$a".into())), &[], false);
        assert_eq!(e.rooms()[0].mentions, 0);

        m.id = EventId("$b".into());
        m.mention = false;
        e.receive_event(&room, m, None).unwrap();
        e.redact(&room, &EventId("$b".into()));
        let msg = e.room(&room).unwrap().find(&EventId("$b".into())).unwrap();
        assert!(msg.redacted && msg.reactions.is_empty());
        // Sans accusé connu au chargement : tout est lu.
        e.apply_receipts(&room, None, &[], true);
        assert_eq!(e.rooms()[0].unread_main, 0);
    }

    #[test]
    fn salons_d_un_espace_et_de_ses_sous_espaces() {
        let mut e = Engine::new(UserId("@moi:test".into()), "Moi");
        let id = |s: &str| RoomId(s.into());
        e.upsert_space(id("!esp"), "Équipe", vec![id("!a"), id("!sous")]);
        e.upsert_space(id("!sous"), "Projet", vec![id("!b"), id("!esp")]);
        let rooms = e.space_rooms(&id("!esp"));
        assert!(rooms.contains(&id("!a")) && rooms.contains(&id("!b")));
        assert_eq!(rooms.len(), 2);
        assert_eq!(e.spaces()[0].name, "Projet");
    }

    #[test]
    fn une_reponse_sans_parent_rejoint_son_fil_quand_il_arrive() {
        let (mut e, _) = demo::engine();
        let room = RoomId("!orphelins:fictif".into());
        e.upsert_room(room.clone(), "Orphelins", "");
        let message = |id: &str, stamp: u64| {
            let mut m = e_message(id);
            m.stamp = stamp;
            m
        };
        let root = EventId("$parent".into());
        e.receive_event(&room, message("$avant", 10), None).unwrap();
        e.receive_event(&room, message("$rep", 30), Some(&root))
            .unwrap();
        let r = e.room(&room).unwrap();
        assert_eq!(r.main().len(), 2);
        assert_eq!(r.main()[1].orphan_of.as_ref(), Some(&root));
        e.prepend_history(&room, vec![(message("$parent", 5), None)], true);
        let r = e.room(&room).unwrap();
        let ids: Vec<_> = r.main().iter().map(|m| m.id.0.as_str()).collect();
        assert_eq!(ids, ["$parent", "$avant"]);
        assert_eq!(r.thread(&root).len(), 1);
        assert!(r.thread(&root)[0].orphan_of.is_none());
    }

    fn e_message(id: &str) -> Message {
        Message {
            id: EventId(id.into()),
            sender: UserId("@alice:exemple.org".into()),
            body: id.into(),
            minute: 0,
            pending: false,
            failed: false,
            orphan_of: None,
            stamp: 0,
            edited: false,
            redacted: false,
            mention: false,
            reactions: Vec::new(),
            reply_to: None,
            attachment: None,
        }
    }

    #[test]
    fn seuls_les_types_connus_s_ouvrent_sans_demander() {
        for name in ["photo.PNG", "contrat.pdf", "notes.md"] {
            assert!(safe_to_open(name), "{name}");
        }
        for name in [
            "facture.pdf.command",
            "a.terminal",
            "page.html",
            "x.dmg",
            "sans-extension",
            "a.docm",
        ] {
            assert!(!safe_to_open(name), "{name}");
        }
    }
}
