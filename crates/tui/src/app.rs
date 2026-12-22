//! État de l'interface et actions de l'utilisateur. L'état Matrix (messages,
//! lu/non-lu, brouillons) vit dans le moteur ; ici, seulement ce qui est propre
//! à cette vue : salon affiché, sélection, fils dépliés, défilement.

use std::collections::{HashMap, HashSet};

use engine::{Command, Engine, EventId, RoomId, Target};
use link::{Action, Client, Host, Incoming, Update};
use ratatui::layout::Rect;

use crate::avatars::Avatars;
use crate::gif::{self, Player};

/// Style d'affichage de la conversation, au choix de l'utilisateur.
/// Seul « cartes » existe pour l'instant ; bulles et flux aéré viendront ensuite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TimelineStyle {
    #[default]
    Cards,
    Bubbles,
    Flow,
}

impl TimelineStyle {
    pub fn id(self) -> &'static str {
        match self {
            Self::Cards => "cartes",
            Self::Bubbles => "bulles",
            Self::Flow => "flux",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "bulles" => Self::Bubbles,
            "flux" => Self::Flow,
            _ => Self::Cards,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Cards => Self::Bubbles,
            Self::Bubbles => Self::Flow,
            Self::Flow => Self::Cards,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Cards => "cartes",
            Self::Bubbles => "bulles",
            Self::Flow => "flux aéré",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Rooms,
    Timeline,
}

/// Ce que montre chaque ligne de la conversation affichée.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Header(usize),
    Body(usize),
    Summary(usize),
    Preview(usize),
    /// « Voir les précédentes », en haut d'un long fil déplié.
    Earlier(usize),
    Reply(usize, usize),
    ReplyBody(usize, usize),
    Composer,
    Separator(usize),
    /// Lignes vides ajoutées en haut pour ancrer une conversation courte en bas.
    Padding,
    Blank(usize),
    /// Séparateur de jour avant le message.
    Day(usize),
    /// Haut de la conversation (début, ou messages plus anciens à charger).
    Top,
}

impl LineKind {
    /// La même ligne après l'ajout de `n` messages plus anciens en tête.
    fn shifted(self, n: usize) -> Self {
        match self {
            Self::Header(i) => Self::Header(i + n),
            Self::Body(i) => Self::Body(i + n),
            Self::Summary(i) => Self::Summary(i + n),
            Self::Preview(i) => Self::Preview(i + n),
            Self::Reply(i, r) => Self::Reply(i + n, r),
            Self::ReplyBody(i, r) => Self::ReplyBody(i + n, r),
            Self::Separator(i) => Self::Separator(i + n),
            Self::Blank(i) => Self::Blank(i + n),
            Self::Day(i) => Self::Day(i + n),
            other => other,
        }
    }
}

/// État de la vue pour un salon : chaque vue garde sa propre position de lecture.
#[derive(Debug, Default)]
pub struct RoomUi {
    pub selected: usize,
    pub expanded: HashSet<EventId>,
    /// Première réponse affichée de chaque fil déplié ; avant elle, « voir les
    /// précédentes » (voir [`App::settle_threads`]).
    pub thread_from: HashMap<EventId, EventId>,
    /// Première ligne affichée.
    pub scroll: usize,
    /// La vue suit la sélection (faux après un défilement à la souris).
    pub follow: bool,
    /// Placer ce message en haut de la vue au prochain affichage.
    pub scroll_to: Option<usize>,
    /// Point de lecture à retrouver après « fil non lu suivant ».
    pub back: Option<(usize, Option<(LineKind, usize)>)>,
    /// Ligne qui doit rester en haut de la vue quand le contenu change ailleurs.
    pub anchor: Option<(LineKind, usize)>,
    /// Messages lus pendant cette visite : ils gardent la marque « nouveau »
    /// jusqu'au changement de salon.
    pub fresh: HashSet<EventId>,
    /// Réponse choisie dans le fil déplié du message sélectionné (racine, rang).
    /// Ignorée si la sélection a changé de message entre-temps.
    pub reply: Option<(EventId, usize)>,
}

/// Géométrie du dernier affichage, pour la souris et le marquage « lu ».
#[derive(Debug, Default)]
pub struct Geometry {
    /// Aperçus d'images affichés : fichier et place en cellules.
    pub images: Vec<(String, (u16, u16))>,
    pub rooms_inner: Rect,
    /// Premier salon affiché dans la colonne des conversations.
    pub rooms_scroll: usize,
    /// La colonne suit le salon choisi (faux après un défilement à la molette).
    pub rooms_follow: bool,
    pub timeline_inner: Rect,
    pub kinds: Vec<LineKind>,
    pub scroll: usize,
    /// Taille de l'écran au dernier rendu (placement des menus).
    pub screen: Rect,
    /// Liens visibles dans la conversation : ligne et colonnes à l'écran, adresse.
    pub links: Vec<LinkSpot>,
}

/// Morceau de lien affiché (un lien coupé sur deux lignes en donne deux).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSpot {
    pub row: u16,
    pub x: u16,
    pub width: u16,
    pub url: String,
}

/// Ce que fait une entrée de menu contextuel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    ToggleThread,
    WholeThread,
    Topic,
    Resend,
    Discard,
    ReplyThread,
    Quote,
    React,
    Copy,
    OpenLink,
    Download,
    Edit,
    Delete,
    ThreadTab,
    OpenRoom,
    RoomTab,
    RoomTabBackground,
    Mute,
    Members,
    JoinCall,
    AcceptInvite,
    DeclineInvite,
}

/// Menu contextuel (clic droit) : position, entrées, entrée en surbrillance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub column: u16,
    pub row: u16,
    pub items: Vec<(String, MenuAction)>,
    pub pick: usize,
}

impl Menu {
    /// Place du menu à l'écran : sous le pointeur, ramené dans l'écran.
    pub fn area(&self, screen: Rect) -> Rect {
        let width = self
            .items
            .iter()
            .map(|(label, _)| unicode_width::UnicodeWidthStr::width(label.as_str()) as u16)
            .max()
            .unwrap_or(0)
            + 4;
        let width = width.min(screen.width);
        let height = (self.items.len() as u16 + 2).min(screen.height);
        let x = self.column.min(screen.right().saturating_sub(width));
        let y = self.row.min(screen.bottom().saturating_sub(height));
        Rect::new(x, y, width, height)
    }

    /// Entrée sous ce point, s'il y en a une.
    pub fn item_at(&self, screen: Rect, column: u16, row: u16) -> Option<usize> {
        let area = self.area(screen);
        let inside =
            column > area.x && column + 1 < area.right() && row > area.y && row + 1 < area.bottom();
        inside.then(|| usize::from(row - area.y - 1))
    }
}

/// D'où vient l'état : le moteur partagé (cas normal) ou un moteur local, si le
/// moteur partagé n'a pas pu démarrer.
pub enum Backend {
    Shared(Client),
    Local(Box<Host>),
}

/// Fenêtre de confirmation au-dessus de la conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    /// Nouveau texte de mon message.
    Edit { target: EventId, text: String },
    /// Fichier à joindre : chemin tapé ou glissé ; vide = image du presse-papiers.
    Attach { target: Target, text: String },
    /// Suppression, avec un motif facultatif (transmis par Matrix).
    Delete {
        target: EventId,
        author: engine::UserId,
        reason: String,
    },
    /// Fichier reçu d'un type qui pourrait exécuter quelque chose.
    Risky { source: String, name: String },
    /// Nouveau sujet du salon.
    Topic { text: String },
    /// Nouveaux droits d'un membre, à confirmer.
    Level { user: engine::UserId, level: i64 },
}

/// Relire ou réécrire le brouillon avec le modèle embarqué de macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assist {
    /// Demande en cours ; `original` : brouillon envoyé au modèle.
    Working {
        kind: polish::Kind,
        target: Target,
        original: String,
    },
    /// Proposition à accepter (Entrée) ou refuser (Échap).
    Proposal {
        kind: polish::Kind,
        target: Target,
        original: String,
        text: String,
    },
}

/// Réponses montrées à l'ouverture d'un long fil, et à chaque « voir les
/// précédentes ».
const THREAD_TAIL: usize = 10;
const THREAD_STEP: usize = 20;

impl RoomUi {
    /// Rang de la première réponse affichée dans ce fil.
    pub fn thread_start(&self, room: &engine::Room, root: &EventId) -> usize {
        self.thread_from
            .get(root)
            .and_then(|from| room.thread(root).iter().position(|m| m.id == *from))
            .unwrap_or(0)
    }
}

/// Nom du rôle qui correspond à un niveau de pouvoir Matrix.
pub fn role_name(level: i64) -> String {
    match level {
        i64::MAX => "créateur".into(),
        100 => "administrateur".into(),
        50 => "modérateur".into(),
        0 => "membre".into(),
        other => format!("niveau {other}"),
    }
}

/// Lance le traitement hors du fil de l'interface ; le résultat revient par
/// `App::assist_done`.
pub type AssistSpawn = Box<dyn Fn(polish::Kind, String)>;

/// Action faite pendant un redémarrage du moteur.
const AWAY: &str = "Le moteur redémarre : ce sera transmis à son retour.";

pub struct App {
    /// Copie locale de l'état du moteur (remplacée à chaque mise à jour).
    pub engine: Engine,
    /// Ordre de la colonne des conversations.
    pub room_order: config::RoomOrder,
    /// Recherche de conversation en cours (`/`) : texte tapé, et rang de la
    /// conversation choisie parmi celles qui correspondent.
    pub search: Option<(String, usize)>,
    /// Saisie de la clé de récupération du chiffrement (jamais gardée ailleurs).
    pub recovery: Option<String>,
    /// Espace choisi : la colonne ne montre que ses salons (`None` : tous).
    pub space: Option<RoomId>,
    /// Message cité par le message en cours d'écriture dans le salon (`R`).
    pub quoting: Option<EventId>,
    /// Première touche d'une suite à deux touches (vim : `gg`, `za`…).
    pub pending: Option<char>,
    /// Écran d'aide (`?`).
    pub help: bool,
    /// Choix d'une réaction pour le message sélectionné (`+`).
    pub reacting: bool,
    /// Emoji tapé ou collé dans le choix de réaction.
    pub reaction_text: String,
    /// Recherche dans la conversation affichée (`/` dans la conversation) :
    /// texte cherché et rang du résultat affiché.
    pub find: Option<(String, usize)>,
    /// Fenêtre des membres du salon (`w`) : rang choisi.
    pub members: Option<usize>,
    /// Message direct demandé : la conversation s'ouvre dès qu'elle existe.
    pub pending_direct: Option<engine::UserId>,
    /// Menu contextuel ouvert (clic droit).
    pub menu: Option<Menu>,
    /// Relire / Réécrire (Ctrl+R / Ctrl+E en écrivant).
    pub assist: Option<Assist>,
    pub assist_spawn: Option<AssistSpawn>,
    /// Liens du message choisi, quand il y en a plusieurs (`u`).
    pub links: Option<Vec<String>>,
    /// Modification ou suppression en cours de confirmation.
    pub dialog: Option<Dialog>,
    /// Relié à un vrai serveur (sinon : maquette fictive, touches F5 et F6).
    pub live: bool,
    /// Fichier de configuration où garder les préférences (absent en maquette).
    pub config_path: Option<std::path::PathBuf>,
    /// Application d'appel Web du serveur (`[call] url` dans la configuration).
    pub call: config::Call,
    /// Onglet consacré à un salon ou à un fil : il n'affiche que lui, en plein écran.
    pub pinned: Option<Target>,
    backend: Backend,
    pub rooms: Vec<RoomId>,
    pub current: usize,
    pub focus: Focus,
    pub ui: HashMap<RoomId, RoomUi>,
    /// Premier message connu de chaque salon : s'il change, des messages plus
    /// anciens sont arrivés en tête et les positions de la vue se décalent.
    firsts: HashMap<RoomId, EventId>,
    /// Historique déjà demandé, par salon (premier message connu alors).
    older_requested: HashMap<RoomId, EventId>,
    pub composer: Option<Target>,
    pub status: String,
    pub quit: bool,
    pub geometry: Geometry,
    pub avatars: Avatars,
    /// La fenêtre a le focus du terminal (un GIF ne s'anime pas derrière).
    pub active: bool,
    /// GIF en cours d'animation.
    pub player: Option<Player>,
    /// Où le lecteur envoie ses images ; absent : pas d'animation.
    pub gif_sink: Option<gif::Sink>,
    /// GIF dont l'original a été demandé pour la sélection en cours.
    gif_asked: Option<EventId>,
    gif_serial: u64,
    pub style: TimelineStyle,
}

impl App {
    pub fn new(engine: Engine, backend: Backend, open: Option<Target>, avatars: Avatars) -> Self {
        let rooms = engine.rooms().into_iter().map(|r| r.id).collect();
        let mut app = App {
            engine,
            pinned: open.clone(),
            backend,
            rooms,
            current: 0,
            focus: Focus::Rooms,
            ui: HashMap::new(),
            firsts: HashMap::new(),
            older_requested: HashMap::new(),
            composer: None,
            status: String::new(),
            quit: false,
            geometry: Geometry::default(),
            room_order: config::RoomOrder::default(),
            live: false,
            config_path: None,
            search: None,
            recovery: None,
            space: None,
            reacting: false,
            reaction_text: String::new(),
            links: None,
            find: None,
            menu: None,
            call: config::Call::default(),
            assist: None,
            assist_spawn: None,
            members: None,
            pending_direct: None,
            pending: None,
            quoting: None,
            help: false,
            dialog: None,
            avatars,
            active: true,
            player: None,
            gif_sink: None,
            gif_asked: None,
            gif_serial: 0,
            style: TimelineStyle::default(),
        };
        app.rooms = app.room_summaries().into_iter().map(|r| r.id).collect();
        match open {
            Some(target) => app.open_target(&target),
            None => app.select_room(0),
        }
        app
    }

    /// Exécute une action : les commandes du moteur s'appliquent tout de suite
    /// à la copie locale, puis partent vers le moteur partagé.
    /// Commande pour le moteur, depuis la boucle des touches.
    pub fn command(&mut self, command: Command) {
        self.act(Action::Engine(command));
    }

    fn act(&mut self, action: Action) {
        if let Action::Engine(command) = &action {
            let _ = self.engine.apply(command);
            self.sync_rooms();
            self.follow_history();
        }
        match &mut self.backend {
            Backend::Shared(client) => {
                if !client.send(action) {
                    self.status = AWAY.into();
                }
            }
            Backend::Local(host) => {
                host.handle(&action);
                self.engine = host.engine.clone();
                self.sync_rooms();
                self.follow_history();
            }
        }
    }

    /// État reçu du moteur partagé. Il n'est adopté qu'une fois toutes nos
    /// requêtes prises en compte, pour ne pas revenir sur une frappe récente.
    /// Renvoie vrai s'il faut redessiner.
    pub fn incoming(&mut self, incoming: Incoming) -> bool {
        let notice = match incoming {
            Incoming::Update(update) => return self.receive(*update),
            Incoming::Lost => "Le moteur redémarre : reconnexion…",
            Incoming::Outdated => "maTrUIx a été mis à jour : quitte (q) et relance cette fenêtre.",
        };
        // Copie locale : remplacée par l'état du moteur à son retour.
        self.engine.set_notice(notice);
        true
    }

    pub fn receive(&mut self, update: Update) -> bool {
        let Backend::Shared(client) = &self.backend else {
            return false;
        };
        if update.ack < client.last_seq() {
            return false;
        }
        // Rien n'est réécrit à l'écran si l'image ne change pas (ratatui ne
        // réécrit que les cellules modifiées).
        if self.status == AWAY {
            self.status.clear();
        }
        self.engine = update.engine;
        self.sync_rooms();
        self.follow_history();
        self.open_pending_direct();
        true
    }

    /// Membres du salon affiché : la liste du serveur, sinon les auteurs des
    /// messages ; moi en dernier, les autres par nom.
    pub fn room_members(&self) -> Vec<engine::UserId> {
        let Some(room) = self.engine.room(self.room_id()) else {
            return Vec::new();
        };
        let mut members = room.members.clone();
        if members.is_empty() {
            for message in room.main() {
                for sender in std::iter::once(&message.sender)
                    .chain(room.thread(&message.id).iter().map(|r| &r.sender))
                {
                    if !members.contains(sender) {
                        members.push(sender.clone());
                    }
                }
            }
        }
        let me = self.engine.me().clone();
        members.sort_by_cached_key(|u| (*u == me, fold(self.engine.display_name(u))));
        members
    }

    pub fn start_members(&mut self) {
        self.members = Some(0);
        let room = self.room_id().clone();
        self.act(Action::Engine(Command::LoadMembers { room }));
    }

    /// `a`, `m`, `s` dans la liste des membres : droits de la personne choisie.
    pub fn members_level(&mut self, level: i64) {
        let Some(user) = self
            .members
            .and_then(|pick| self.room_members().get(pick).cloned())
        else {
            return;
        };
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        let name = self.engine.display_name(&user);
        if room.level(&user) == level {
            self.status = format!("{name} : déjà {}.", role_name(level));
        } else if !room.may_set_level(self.engine.me(), &user, level) {
            self.status = format!("Tu n'as pas les droits pour changer ceux de {name}.");
        } else {
            self.members = None;
            self.dialog = Some(Dialog::Level { user, level });
        }
    }

    /// À appeler après chaque affichage : anime le GIF sélectionné s'il est
    /// visible et la fenêtre active, sinon l'arrête. Vrai s'il faut redessiner.
    pub fn animate(&mut self) -> bool {
        let wanted = self.wanted_gif();
        if let Some(player) = &self.player {
            if wanted.as_ref().is_some_and(|(_, a, place)| {
                a.preview.as_ref() == Some(&player.preview) && *place == player.area
            }) {
                return false;
            }
            let shown = player.frame.is_some();
            self.player = None;
            return shown || wanted.is_some();
        }
        let Some((id, attachment, area)) = wanted else {
            self.gif_asked = None;
            return false;
        };
        let (Some(preview), Some((font, compress)), Some(sink)) = (
            attachment.preview,
            self.avatars.animation(),
            self.gif_sink.clone(),
        ) else {
            return false;
        };
        match attachment.animation {
            Some(file) => {
                let Some(cells) = self.avatars.preview_size(&preview, area) else {
                    return false;
                };
                self.gif_serial += 1;
                self.player = Some(Player::start(
                    self.gif_serial,
                    file.into(),
                    preview,
                    area,
                    cells,
                    font,
                    compress,
                    sink,
                ));
            }
            None if self.gif_asked.as_ref() != Some(&id) => {
                self.gif_asked = Some(id.clone());
                let room = self.room_id().clone();
                self.act(Action::Engine(Command::Animate { room, message: id }));
            }
            None => {}
        }
        false
    }

    /// Le GIF du message sélectionné, avec la taille de sa place à l'écran.
    fn wanted_gif(&self) -> Option<(EventId, engine::Attachment, (u16, u16))> {
        if !self.active || self.focus != Focus::Timeline {
            return None;
        }
        let (id, _) = self.selected_target()?;
        let message = self.engine.room(self.room_id())?.find(&id)?;
        let attachment = message.attachment.clone().filter(|a| a.animated)?;
        let preview = attachment.preview.as_ref()?;
        let (_, place) = self
            .geometry
            .images
            .iter()
            .find(|(path, _)| path == preview)?;
        let place = *place;
        Some((id, attachment, place))
    }

    pub fn gif_frame(&mut self, frame: gif::Frame) {
        if let Some(player) = self.player.as_mut().filter(|p| p.id == frame.player) {
            player.receive(frame.image);
        }
    }

    /// `t` : changer le sujet du salon.
    pub fn start_topic(&mut self) {
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        if room.can_topic {
            let text = room.topic.clone();
            self.dialog = Some(Dialog::Topic { text });
        } else {
            self.status = "Tu n'as pas les droits pour changer le sujet de ce salon.".into();
        }
    }

    pub fn members_move(&mut self, delta: isize) {
        let len = self.room_members().len();
        if let Some(pick) = &mut self.members
            && len > 0
        {
            *pick = (*pick as isize + delta).clamp(0, len as isize - 1) as usize;
        }
    }

    /// Entrée dans la fenêtre des membres : message direct avec la personne.
    pub fn members_open(&mut self) {
        let Some(pick) = self.members.take() else {
            return;
        };
        let Some(user) = self.room_members().get(pick).cloned() else {
            return;
        };
        if user == *self.engine.me() {
            return;
        }
        self.pending_direct = Some(user.clone());
        self.status = format!(
            "Ouverture de la conversation avec {}…",
            self.engine.display_name(&user)
        );
        self.act(Action::Engine(Command::OpenDirect { user }));
        self.open_pending_direct();
    }

    /// Sélectionne le message direct demandé dès qu'il est connu.
    fn open_pending_direct(&mut self) {
        let Some(user) = &self.pending_direct else {
            return;
        };
        let Some(room) = self.engine.direct_room(user).cloned() else {
            return;
        };
        self.pending_direct = None;
        self.space = None;
        self.search = None;
        let rooms = self.visible_rooms();
        if let Some(index) = rooms.iter().position(|r| r.id == room) {
            self.select_room(index);
            self.focus = Focus::Timeline;
            self.status.clear();
        }
    }

    /// Des messages plus anciens arrivés en tête décalent les rangs : la
    /// sélection, l'ancre de défilement et le point de retour suivent.
    pub fn follow_history(&mut self) {
        let firsts: Vec<(RoomId, EventId)> = self
            .engine
            .rooms()
            .iter()
            .filter_map(|r| {
                Some((
                    r.id.clone(),
                    self.engine.room(&r.id)?.main().first()?.id.clone(),
                ))
            })
            .collect();
        for (room_id, first) in firsts {
            let previous = self.firsts.insert(room_id.clone(), first.clone());
            let Some(previous) = previous.filter(|p| *p != first) else {
                continue;
            };
            let Some(n) = self
                .engine
                .room(&room_id)
                .and_then(|r| r.main_index(&previous))
                .filter(|&n| n > 0)
            else {
                continue;
            };
            if let Some(ui) = self.ui.get_mut(&room_id) {
                ui.selected += n;
                ui.scroll_to = ui.scroll_to.map(|i| i + n);
                ui.anchor = ui.anchor.map(|(kind, delta)| (kind.shifted(n), delta));
                ui.back = ui
                    .back
                    .take()
                    .map(|(i, anchor)| (i + n, anchor.map(|(k, d)| (k.shifted(n), d))));
            }
        }
    }

    /// En haut de la conversation : demande les messages plus anciens (une
    /// fois par premier message connu).
    pub fn request_older(&mut self) {
        if self.geometry.scroll > 0 {
            return;
        }
        let room_id = self.room_id().clone();
        let Some(room) = self.engine.room(&room_id) else {
            return;
        };
        let Some(first) = room.main().first().map(|m| m.id.clone()) else {
            return;
        };
        if room.history_complete || self.older_requested.get(&room_id) == Some(&first) {
            return;
        }
        self.older_requested.insert(room_id.clone(), first);
        self.act(Action::Engine(Command::LoadOlder { room: room_id }));
    }

    /// Suit la liste des salons du moteur : avec un vrai serveur, elle arrive
    /// après le démarrage (et peut s'allonger). Le salon affiché reste le même.
    pub fn sync_rooms(&mut self) {
        let ids: Vec<RoomId> = self.room_summaries().into_iter().map(|r| r.id).collect();
        if ids == self.rooms {
            return;
        }
        let current = self.rooms.get(self.current).cloned();
        let was_empty = self.rooms.is_empty();
        self.rooms = ids;
        self.current = current
            .and_then(|c| self.rooms.iter().position(|r| *r == c))
            .unwrap_or(0);
        if was_empty && !self.rooms.is_empty() {
            match self.pinned.clone() {
                Some(target) => {
                    self.status.clear();
                    self.open_target(&target);
                }
                None => self.select_room(0),
            }
        }
    }

    /// Salons dans l'ordre choisi : dernière activité en haut (à égalité,
    /// ordre du moteur), ou alphabétique.
    pub fn room_summaries(&self) -> Vec<engine::RoomSummary> {
        let mut rooms = self.engine.rooms();
        match self.room_order {
            config::RoomOrder::Activity => {
                rooms.sort_by_key(|r| std::cmp::Reverse((r.activity, r.recent)))
            }
            config::RoomOrder::Alphabetical => {
                rooms.sort_by_cached_key(|r| r.name.to_lowercase());
            }
        }
        // Invitations en tête (tri stable : leur ordre est gardé).
        rooms.sort_by_key(|r| r.invite.is_none());
        rooms
    }

    /// Invitation en attente dans le salon affiché.
    pub fn current_invite(&self) -> Option<&str> {
        self.engine.room(self.room_id())?.invite.as_deref()
    }

    /// `M` : coupe ou rétablit les alertes du salon affiché.
    /// `C` : rejoindre l'appel du salon (ou entrer dans le salon vidéo) dans le
    /// navigateur, avec l'application d'appel du serveur. Le client n'embarque
    /// ni audio ni vidéo.
    pub fn join_call(&mut self) {
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        if !room.video && room.call.is_empty() {
            self.status = "Pas d'appel en cours dans ce salon.".into();
            return;
        }
        match self.call.link(&room.id.0) {
            Some(url) => {
                self.open_url(&url);
                if self.status.starts_with("Lien ouvert") {
                    self.status = if url.starts_with("http") {
                        "Appel ouvert dans le navigateur.".into()
                    } else {
                        "Salon ouvert dans l'application d'appel : rejoins l'appel depuis là."
                            .into()
                    };
                }
            }
            None => {
                self.status = "Aucune application d'appel réglée : ajoute [call] url dans la configuration (voir le README).".into();
            }
        }
    }

    pub fn toggle_mute(&mut self) {
        let room = self.room_id().clone();
        let Some(muted) = self.engine.room(&room).map(|r| !r.muted) else {
            return;
        };
        self.status = if muted {
            "Alertes coupées pour ce salon.".into()
        } else {
            "Alertes rétablies pour ce salon.".into()
        };
        self.act(Action::Engine(Command::SetMuted { room, muted }));
    }

    /// Accepter (vrai) ou refuser l'invitation du salon affiché.
    pub fn answer_invite(&mut self, accept: bool) {
        if self.current_invite().is_none() {
            return;
        }
        let room = self.room_id().clone();
        self.status = if accept {
            "Invitation acceptée : chargement du salon…".into()
        } else {
            "Invitation refusée.".into()
        };
        self.act(Action::Engine(if accept {
            Command::AcceptInvite { room }
        } else {
            Command::DeclineInvite { room }
        }));
    }

    /// Salons affichés dans la colonne : tous, ou ceux qui correspondent à la
    /// recherche (sans tenir compte des majuscules ni des accents).
    pub fn visible_rooms(&self) -> Vec<engine::RoomSummary> {
        let mut rooms = self.room_summaries();
        if let Some(space) = &self.space {
            let members = self.engine.space_rooms(space);
            rooms.retain(|r| members.contains(&r.id));
        }
        match &self.search {
            Some((query, _)) if !query.trim().is_empty() => {
                let query = fold(query.trim());
                rooms
                    .into_iter()
                    .filter(|r| fold(&r.name).contains(&query))
                    .collect()
            }
            _ => rooms,
        }
    }

    /// Rang, dans la colonne affichée (filtre d'espace compris), de la
    /// conversation mise en évidence ; aucun si elle est filtrée.
    pub fn highlighted_room(&self) -> Option<usize> {
        match &self.search {
            Some((_, pick)) => Some(*pick),
            None => {
                let current = self.rooms.get(self.current)?;
                self.visible_rooms().iter().position(|r| r.id == *current)
            }
        }
    }

    /// Nom de l'espace choisi, s'il y en a un.
    pub fn space_name(&self) -> Option<&str> {
        let id = self.space.as_ref()?;
        self.engine
            .spaces()
            .iter()
            .find(|s| &s.id == id)
            .map(|s| s.name.as_str())
    }

    /// Espace suivant (puis « toutes les conversations »).
    pub fn next_space(&mut self) {
        let spaces = self.engine.spaces();
        if spaces.is_empty() {
            self.status = "Aucun espace.".into();
            return;
        }
        let next = match &self.space {
            None => Some(0),
            Some(id) => spaces
                .iter()
                .position(|s| &s.id == id)
                .map(|i| i + 1)
                .filter(|&i| i < spaces.len()),
        };
        self.space = next.map(|i| spaces[i].id.clone());
        self.status = match self.space_name() {
            Some(name) => format!("Espace : {name}"),
            None => "Toutes les conversations".into(),
        };
        self.geometry.rooms_scroll = 0;
        self.geometry.rooms_follow = true;
        // La conversation choisie hors de l'espace : prendre la première visible.
        if let Some(first) = self.visible_rooms().first()
            && !self.visible_rooms().iter().any(|r| &r.id == self.room_id())
            && let Some(index) = self.rooms.iter().position(|r| *r == first.id)
        {
            self.select_room(index);
        }
    }

    pub fn start_recovery(&mut self) {
        self.recovery = Some(String::new());
    }

    /// Envoie la clé au moteur (qui la passe au serveur sans la garder).
    pub fn recovery_submit(&mut self) {
        let Some(key) = self.recovery.take() else {
            return;
        };
        if key.trim().is_empty() {
            return;
        }
        self.act(Action::Engine(Command::Recover {
            key: engine::Secret(key),
        }));
    }

    pub fn start_search(&mut self) {
        self.search = Some((String::new(), 0));
        self.focus = Focus::Rooms;
        self.geometry.rooms_follow = true;
    }

    pub fn search_edit(&mut self, f: impl FnOnce(&mut String)) {
        if let Some((query, pick)) = &mut self.search {
            f(query);
            *pick = 0;
        }
        self.geometry.rooms_follow = true;
    }

    pub fn search_move(&mut self, delta: isize) {
        let count = self.visible_rooms().len();
        if let Some((_, pick)) = &mut self.search {
            *pick = pick
                .saturating_add_signed(delta)
                .min(count.saturating_sub(1));
        }
        self.geometry.rooms_follow = true;
    }

    /// Entrée : ouvre la conversation choisie et ferme la recherche.
    pub fn search_open(&mut self) {
        let chosen = self
            .highlighted_room()
            .and_then(|i| self.visible_rooms().into_iter().nth(i));
        self.search = None;
        match chosen {
            Some(room) => {
                if let Some(index) = self.rooms.iter().position(|r| *r == room.id) {
                    self.select_room(index);
                }
                self.focus = Focus::Timeline;
            }
            None => self.status = "Aucune conversation ne correspond.".into(),
        }
    }

    pub fn search_close(&mut self) {
        self.search = None;
        self.geometry.rooms_follow = true;
    }

    /// Passe d'un ordre à l'autre ; le salon choisi reste choisi. Gardé dans
    /// le fichier de configuration s'il existe.
    /// `S` : style de conversation suivant, gardé dans la configuration.
    pub fn next_style(&mut self) {
        self.style = self.style.next();
        self.status = format!("Style : {} (S pour le suivant)", self.style.label());
        if let Some(path) = &self.config_path
            && let Ok(Some(mut config)) = config::load(path)
        {
            config.display.style = self.style.id().to_owned();
            if config::save(path, &config).is_err() {
                self.status.push_str(" (préférence non enregistrée)");
            }
        }
    }

    /// `T` : palette de couleurs suivante, gardée dans la configuration.
    pub fn next_theme(&mut self) {
        let palette = crate::theme::next();
        self.status = format!("Thème : {} (T pour le suivant)", palette.name);
        if let Some(path) = &self.config_path
            && let Ok(Some(mut config)) = config::load(path)
        {
            config.display.theme = palette.id.to_owned();
            if config::save(path, &config).is_err() {
                self.status.push_str(" (préférence non enregistrée)");
            }
        }
    }

    pub fn toggle_room_order(&mut self) {
        self.room_order = match self.room_order {
            config::RoomOrder::Activity => config::RoomOrder::Alphabetical,
            config::RoomOrder::Alphabetical => config::RoomOrder::Activity,
        };
        self.sync_rooms();
        self.geometry.rooms_follow = true;
        self.status = match self.room_order {
            config::RoomOrder::Activity => "Conversations : dernière active en haut.",
            config::RoomOrder::Alphabetical => "Conversations : ordre alphabétique.",
        }
        .into();
        if let Some(path) = &self.config_path
            && let Ok(Some(mut config)) = config::load(path)
        {
            config.display.room_order = self.room_order;
            if config::save(path, &config).is_err() {
                self.status.push_str(" (préférence non enregistrée)");
            }
        }
    }

    /// Salon affiché ; tant qu'aucun salon n'est chargé, un identifiant vide.
    pub fn room_id(&self) -> &RoomId {
        static NONE: std::sync::LazyLock<RoomId> =
            std::sync::LazyLock::new(|| RoomId(String::new()));
        self.rooms.get(self.current).unwrap_or(&NONE)
    }

    pub fn room_ui(&self) -> &RoomUi {
        static EMPTY: std::sync::LazyLock<RoomUi> = std::sync::LazyLock::new(RoomUi::default);
        self.ui.get(self.room_id()).unwrap_or(&EMPTY)
    }

    pub fn room_ui_mut(&mut self) -> &mut RoomUi {
        let id = self.room_id().clone();
        self.ui.entry(id).or_default()
    }

    fn main_len(&self) -> usize {
        self.engine
            .room(self.room_id())
            .map_or(0, |r| r.main().len())
    }

    pub fn selected_id(&self) -> Option<EventId> {
        let room = self.engine.room(self.room_id())?;
        room.main()
            .get(self.room_ui().selected)
            .map(|m| m.id.clone())
    }

    pub fn select_room(&mut self, index: usize) {
        if index >= self.rooms.len() {
            return;
        }
        if let Some(previous) = self.rooms.get(self.current).cloned()
            && previous != self.rooms[index]
            && let Some(ui) = self.ui.get_mut(&previous)
        {
            ui.fresh.clear();
        }
        self.current = index;
        self.geometry.rooms_follow = true;
        self.composer = None;
        let id = self.room_id().clone();
        if !self.ui.contains_key(&id) {
            let Some(room) = self.engine.room(&id) else {
                return;
            };
            let len = room.main().len();
            let first_unread = (0..len).find(|&i| !room.is_main_read(i));
            let state = RoomUi {
                selected: first_unread.unwrap_or(len.saturating_sub(1)),
                follow: true,
                ..RoomUi::default()
            };
            self.ui.insert(id, state);
        }
    }

    /// Positionne la vue sur une cible : salon, ou fil déplié.
    pub fn open_target(&mut self, target: &Target) {
        let Some(index) = self.rooms.iter().position(|r| r == target.room()) else {
            self.status = format!("cible inconnue : {target}");
            self.select_room(0);
            return;
        };
        self.select_room(index);
        self.focus = Focus::Timeline;
        if let Target::Thread(_, root) = target {
            let position = self
                .engine
                .room(target.room())
                .and_then(|r| r.main_index(root));
            if let Some(i) = position {
                let ui = self.room_ui_mut();
                ui.selected = i;
                ui.expanded.insert(root.clone());
                ui.scroll_to = Some(i);
                ui.follow = true;
            }
        }
    }

    /// Ce que la fenêtre signale à Rex : titre, et non-lus de ce qu'elle montre
    /// (tous les salons pour la fenêtre principale, sa cible pour un onglet).
    pub fn rex_status(&self) -> (rex_adapter::status::State, String, Option<String>) {
        use rex_adapter::status::State;
        let (title, unread, threads) = match &self.pinned {
            None => {
                let rooms = self.engine.rooms();
                (
                    String::from("maTrUIx"),
                    rooms.iter().map(|r| r.unread_main).sum(),
                    rooms.iter().map(|r| r.unread_threads).sum(),
                )
            }
            Some(Target::Room(id)) => match self.engine.room(id) {
                Some(room) => (room.name.clone(), room.unread_main(), room.unread_threads()),
                None => (String::from("maTrUIx"), 0, 0),
            },
            Some(Target::Thread(id, root)) => match self.engine.room(id) {
                Some(room) => (
                    format!("Fil · {}", room.name),
                    room.unread_in_thread(root),
                    0,
                ),
                None => (String::from("maTrUIx"), 0, 0),
            },
        };
        let mentions: usize = match &self.pinned {
            None => self
                .engine
                .rooms()
                .iter()
                .filter(|r| !r.muted)
                .map(|r| r.mentions)
                .sum(),
            Some(target) => self
                .engine
                .room(target.room())
                .map(|r| r.unread_mentions())
                .unwrap_or(0),
        };
        let mut parts = Vec::new();
        if mentions > 0 {
            parts.push(if mentions == 1 {
                "1 mention".to_owned()
            } else {
                format!("{mentions} mentions")
            });
        }
        if unread > 0 {
            parts.push(if unread == 1 {
                "1 non lu".to_owned()
            } else {
                format!("{unread} non lus")
            });
        }
        if threads > 0 {
            parts.push(if threads == 1 {
                "1 fil actif".to_owned()
            } else {
                format!("{threads} fils actifs")
            });
        }
        if parts.is_empty() {
            (State::Idle, title, None)
        } else if mentions > 0 {
            (State::Blocked, title, Some(parts.join(" · ")))
        } else {
            (State::Done, title, Some(parts.join(" · ")))
        }
    }

    /// Index du message parent, dans un onglet consacré à un fil.
    pub fn pinned_thread(&self) -> Option<usize> {
        let Some(Target::Thread(room, root)) = &self.pinned else {
            return None;
        };
        self.engine.room(room)?.main_index(root)
    }

    /// Quitter la conversation pour la liste des salons (sauf dans un onglet).
    pub fn leave_timeline(&mut self) {
        if self.pinned.is_none() {
            self.focus = Focus::Rooms;
        }
    }

    /// Revient à la fenêtre principale (depuis un onglet de salon ou de fil).
    pub fn back_to_main(&mut self) {
        let command = match std::env::current_exe() {
            Ok(exe) => vec![exe.to_string_lossy().into_owned()],
            Err(e) => {
                self.status = format!("Exécutable introuvable : {e}");
                return;
            }
        };
        let block = std::fs::read_to_string(link::main_block_file()).ok();
        self.status = match rex_adapter::open_main(block.as_deref().map(str::trim), &command) {
            Ok(rex_adapter::Opened::Focused | rex_adapter::Opened::AlreadyOpen) => String::new(),
            Ok(rex_adapter::Opened::Created) => "Fenêtre principale ouverte.".into(),
            Err(e) => format!("Rex : {e}"),
        };
    }

    pub fn toggle_focus(&mut self) {
        if self.pinned.is_some() {
            return;
        }
        self.focus = match self.focus {
            Focus::Rooms => Focus::Timeline,
            Focus::Timeline => Focus::Rooms,
        };
    }

    pub fn move_room(&mut self, delta: isize) {
        if self.pinned.is_some() {
            return;
        }
        // On parcourt la colonne telle qu'elle est affichée (filtre d'espace
        // compris), pas la liste complète.
        let visible = self.visible_rooms();
        if visible.is_empty() {
            return;
        }
        let next = match self.highlighted_room() {
            Some(at) => at.saturating_add_signed(delta).min(visible.len() - 1),
            None => 0,
        };
        if let Some(index) = self.rooms.iter().position(|r| *r == visible[next].id) {
            self.select_room(index);
        }
    }

    /// Fil affiché sous son message (déplié, ou onglet de ce fil).
    fn thread_open(&self, root: &EventId) -> bool {
        self.room_ui().expanded.contains(root)
            || matches!(&self.pinned, Some(Target::Thread(_, r)) if r == root)
    }

    /// Rang de la réponse choisie dans le fil du message sélectionné.
    pub fn selected_reply(&self) -> Option<usize> {
        let room = self.engine.room(self.room_id())?;
        let root = room.main().get(self.room_ui().selected)?;
        let (on, r) = self.room_ui().reply.clone()?;
        (on == root.id && self.thread_open(&root.id) && r < room.thread(&root.id).len())
            .then_some(r)
    }

    /// Message visé par les actions (réagir, modifier, supprimer) : la réponse
    /// choisie, sinon le message sélectionné. Avec la racine de son fil.
    pub fn selected_target(&self) -> Option<(EventId, Option<EventId>)> {
        let room = self.engine.room(self.room_id())?;
        let root = room.main().get(self.room_ui().selected)?;
        match self.selected_reply() {
            Some(r) => Some((room.thread(&root.id)[r].id.clone(), Some(root.id.clone()))),
            None => Some((root.id.clone(), None)),
        }
    }

    /// Fixe la première réponse affichée de chaque fil déplié (à appeler avant
    /// chaque affichage). Un long fil s'ouvre sur ses dernières réponses, et au
    /// moins sur la première non lue ; ce début ne bouge plus ensuite, même
    /// quand elles deviennent lues, sauf si on remonte au-dessus.
    pub fn settle_threads(&mut self) {
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        let ui = self.room_ui();
        let mut from = HashMap::new();
        for message in room.main() {
            let root = &message.id;
            let replies = room.thread(root);
            let composing = matches!(&self.composer, Some(Target::Thread(_, r)) if r == root);
            if replies.is_empty() || !(self.thread_open(root) || composing) {
                continue;
            }
            let known = ui
                .thread_from
                .get(root)
                .and_then(|id| replies.iter().position(|m| m.id == *id));
            let start = known.unwrap_or_else(|| {
                let unread = room.unread_in_thread(root);
                let start = replies.len().saturating_sub(THREAD_TAIL.max(unread));
                // Pour une ou deux réponses, autant tout montrer.
                if start <= 2 { 0 } else { start }
            });
            from.insert(root.clone(), (start, replies));
        }
        if let (Some(r), Some(selected)) = (self.selected_reply(), room.main().get(ui.selected))
            && let Some((start, _)) = from.get_mut(&selected.id)
            && r < *start
        {
            *start = (r + 1).saturating_sub(THREAD_STEP);
        }
        let from: HashMap<EventId, EventId> = from
            .into_iter()
            .map(|(root, (start, replies))| (root, replies[start].id.clone()))
            .collect();
        if ui.thread_from != from {
            self.room_ui_mut().thread_from = from;
        }
    }

    /// Clic sur « voir les précédentes » (ou `all` : tout le fil).
    pub fn show_earlier(&mut self, i: usize, all: bool) {
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        let Some(root) = room.main().get(i).map(|m| m.id.clone()) else {
            return;
        };
        let start = self.room_ui().thread_start(room, &root);
        let start = if all {
            0
        } else {
            start.saturating_sub(THREAD_STEP)
        };
        if let Some(first) = room.thread(&root).get(start).map(|m| m.id.clone()) {
            self.room_ui_mut().thread_from.insert(root, first);
        }
    }

    /// `zR` / `zM` : déplie ou replie tous les fils de la conversation.
    pub fn set_all_threads_open(&mut self, open: bool) {
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        let roots: HashSet<EventId> = room
            .main()
            .iter()
            .filter(|m| open && !room.thread(&m.id).is_empty())
            .map(|m| m.id.clone())
            .collect();
        let ui = self.room_ui_mut();
        ui.expanded = roots;
        ui.reply = None;
        ui.follow = true;
    }

    /// Avance d'un cran à la fois, en passant par les réponses des fils dépliés.
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.main_len();
        if len == 0 {
            return;
        }
        let pinned = self.pinned_thread().is_some();
        for _ in 0..delta.unsigned_abs() {
            let Some(room) = self.engine.room(self.room_id()) else {
                return;
            };
            let selected = self.room_ui().selected.min(len - 1);
            let root = room.main()[selected].id.clone();
            let count = if self.thread_open(&root) {
                room.thread(&root).len()
            } else {
                0
            };
            let reply = self.selected_reply();
            let (next, next_reply) = if delta > 0 {
                match reply {
                    None if count > 0 => (selected, Some(self.room_ui().thread_start(room, &root))),
                    Some(r) if r + 1 < count => (selected, Some(r + 1)),
                    _ if pinned || selected + 1 >= len => (selected, reply),
                    _ => (selected + 1, None),
                }
            } else {
                match reply {
                    Some(0) => (selected, None),
                    Some(r) => (selected, Some(r - 1)),
                    None if pinned || selected == 0 => (selected, None),
                    None => {
                        let previous = room.main()[selected - 1].id.clone();
                        let n = if self.thread_open(&previous) {
                            room.thread(&previous).len()
                        } else {
                            0
                        };
                        (selected - 1, n.checked_sub(1))
                    }
                }
            };
            let next_root = room.main()[next].id.clone();
            let ui = self.room_ui_mut();
            ui.selected = next;
            ui.reply = next_reply.map(|r| (next_root, r));
            ui.follow = true;
        }
    }

    /// `y` : copie le texte du message choisi dans le presse-papiers.
    pub fn yank(&mut self) {
        let Some((target, _)) = self.selected_target() else {
            return;
        };
        let Some(message) = self
            .engine
            .room(self.room_id())
            .and_then(|r| r.find(&target))
        else {
            return;
        };
        let text = match (&message.attachment, message.body.is_empty()) {
            (Some(a), true) => a.name.clone(),
            _ => message.body.clone(),
        };
        self.status = match crate::clipboard::copy_text(&text) {
            Ok(()) => "Message copié.".into(),
            Err(e) => format!("Copie impossible : {e}"),
        };
    }

    /// Ouvre ou replie le fil du message choisi (`zo`, `zc`).
    pub fn set_thread_open(&mut self, open: bool) {
        let Some(id) = self.selected_id() else { return };
        if self.room_ui().expanded.contains(&id) != open {
            self.toggle_thread();
        }
    }

    pub fn select_edge(&mut self, last: bool) {
        let len = self.main_len();
        let ui = self.room_ui_mut();
        ui.selected = if last { len.saturating_sub(1) } else { 0 };
        ui.follow = true;
    }

    /// Molette : fait défiler la colonne des conversations si la souris est
    /// dessus, sinon la conversation.
    pub fn wheel(&mut self, column: u16, row: u16, delta: isize) {
        if self.geometry.rooms_inner.contains((column, row).into()) {
            self.geometry.rooms_follow = false;
            self.geometry.rooms_scroll = self
                .geometry
                .rooms_scroll
                .saturating_add_signed(delta.signum());
        } else {
            self.scroll_by(delta);
        }
    }

    pub fn scroll_by(&mut self, delta: isize) {
        let ui = self.room_ui_mut();
        ui.scroll = ui.scroll.saturating_add_signed(delta);
        ui.follow = false;
        ui.anchor = None;
    }

    pub fn toggle_thread(&mut self) {
        let Some(id) = self.selected_id() else { return };
        let has_thread = self
            .engine
            .room(self.room_id())
            .is_some_and(|r| !r.thread(&id).is_empty());
        if !has_thread {
            self.status = "Ce message n'a pas de fil : r pour y répondre.".into();
            return;
        }
        let ui = self.room_ui_mut();
        if !ui.expanded.remove(&id) {
            ui.expanded.insert(id.clone());
        }
        ui.follow = true;
        if matches!(&self.composer, Some(Target::Thread(_, root)) if root == &id) {
            self.composer = None;
        }
    }

    /// Le message choisi a-t-il été refusé par le serveur ?
    pub fn selected_failed(&self) -> bool {
        self.selected_target().is_some_and(|(target, _)| {
            self.engine
                .room(self.room_id())
                .and_then(|r| r.find(&target))
                .is_some_and(|m| m.failed)
        })
    }

    /// Entrée sur un message non envoyé : nouvel essai.
    pub fn resend(&mut self) {
        if let Some((message, _)) = self.selected_target() {
            let room = self.room_id().clone();
            self.act(Action::Engine(Command::Resend { room, message }));
        }
    }

    /// Suppr sur un message non envoyé : il disparaît d'ici, et n'est jamais
    /// parti.
    pub fn discard(&mut self) {
        if let Some((message, _)) = self.selected_target() {
            let room = self.room_id().clone();
            self.act(Action::Engine(Command::Discard { room, message }));
            self.status = "Message abandonné.".into();
        }
    }

    /// `e` : modifier mon message choisi (texte prérempli).
    pub fn start_edit(&mut self) {
        let Some((target, _)) = self.selected_target() else {
            return;
        };
        let me = self.engine.me().clone();
        let Some(message) = self
            .engine
            .room(self.room_id())
            .and_then(|r| r.find(&target))
        else {
            return;
        };
        if message.sender != me {
            self.status = "On ne peut modifier que ses propres messages.".into();
        } else if message.redacted {
            self.status = "Message supprimé : rien à modifier.".into();
        } else if message.pending || message.failed {
            self.status = "Ce message n'est pas encore envoyé.".into();
        } else {
            self.dialog = Some(Dialog::Edit {
                text: message.body.clone(),
                target,
            });
        }
    }

    /// Suppr : supprimer mon message, ou celui d'un autre si je modère le salon.
    pub fn start_delete(&mut self) {
        let Some((target, _)) = self.selected_target() else {
            return;
        };
        let me = self.engine.me().clone();
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        let Some(message) = room.find(&target) else {
            return;
        };
        if message.failed {
            self.discard();
        } else if message.pending {
            self.status = "Message en cours d'envoi : réessaie dans un instant.".into();
        } else if message.redacted {
            self.status = "Message déjà supprimé.".into();
        } else if message.sender != me && !room.moderator {
            self.status =
                "Supprimer le message d'un autre demande d'être modérateur du salon.".into();
        } else {
            self.dialog = Some(Dialog::Delete {
                author: message.sender.clone(),
                reason: String::new(),
                target,
            });
        }
    }

    /// `a` : joindre un fichier (dans le fil ouvert, sinon dans le salon).
    pub fn start_attach(&mut self) {
        let target = match (&self.pinned, &self.composer) {
            (Some(t @ Target::Thread(..)), _) => t.clone(),
            (_, Some(t)) => t.clone(),
            _ => Target::Room(self.room_id().clone()),
        };
        self.dialog = Some(Dialog::Attach {
            target,
            text: String::new(),
        });
    }

    /// `d` : enregistrer la pièce jointe choisie dans Téléchargements et l'ouvrir.
    pub fn download_selected(&mut self) {
        let Some((target, _)) = self.selected_target() else {
            return;
        };
        let attachment = self
            .engine
            .room(self.room_id())
            .and_then(|r| r.find(&target))
            .and_then(|m| m.attachment.clone());
        match attachment {
            None => self.status = "Ce message n'a pas de pièce jointe.".into(),
            Some(a) if a.source.is_empty() => {
                self.status = "Pièce jointe en cours d'envoi.".into();
            }
            Some(a) if !self.live => {
                self.status = format!("Maquette : {} n'existe pas vraiment.", a.name);
            }
            Some(a) if !engine::safe_to_open(&a.name) => {
                self.dialog = Some(Dialog::Risky {
                    source: a.source,
                    name: a.name,
                });
            }
            Some(a) => self.download(a.source, a.name, true),
        }
    }

    fn download(&mut self, source: String, name: String, open: bool) {
        self.status = format!("Téléchargement de {name}…");
        self.act(Action::Engine(Command::Download { source, name, open }));
    }

    /// `o` dans l'avertissement : enregistrer et ouvrir quand même.
    pub fn open_risky(&mut self) {
        if let Some(Dialog::Risky { source, name }) = self.dialog.take() {
            self.download(source, name, true);
        }
    }

    /// Entrée dans la fenêtre de modification ou de suppression.
    pub fn dialog_submit(&mut self) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let room = self.room_id().clone();
        match dialog {
            Dialog::Edit { target, text } => {
                let unchanged = self
                    .engine
                    .room(&room)
                    .and_then(|r| r.find(&target))
                    .is_some_and(|m| m.body == text);
                if text.trim().is_empty() || unchanged {
                    return;
                }
                self.act(Action::Engine(Command::Edit {
                    room,
                    target,
                    body: text,
                }));
                self.status = "Message modifié.".into();
            }
            Dialog::Attach { target, text } => {
                let path = match clean_path(&text) {
                    Some(path) => path,
                    None => match crate::clipboard::save_image() {
                        Ok(path) => path,
                        Err(e) => {
                            self.status = e;
                            return;
                        }
                    },
                };
                if !std::path::Path::new(&path).is_file() {
                    self.status = format!("Fichier introuvable : {path}");
                    return;
                }
                self.act(Action::Engine(Command::SendFile { target, path }));
                self.status = "Envoi du fichier…".into();
            }
            Dialog::Risky { source, name } => self.download(source, name, false),
            Dialog::Topic { text } => {
                let topic = text.trim().to_owned();
                if self.engine.room(&room).is_some_and(|r| r.topic != topic) {
                    self.act(Action::Engine(Command::SetTopic { room, topic }));
                }
            }
            Dialog::Level { user, level } => {
                self.act(Action::Engine(Command::SetLevel { room, user, level }));
            }
            Dialog::Delete {
                target,
                author,
                reason,
            } => {
                self.act(Action::Engine(Command::Delete {
                    room,
                    target,
                    author,
                    reason,
                }));
                self.status = "Message supprimé.".into();
            }
        }
    }

    pub fn start_react(&mut self) {
        if self.selected_target().is_some() {
            self.reacting = true;
            self.reaction_text.clear();
        }
    }

    pub fn start_find(&mut self) {
        self.find = Some((String::new(), 0));
    }

    /// Messages de la conversation (et réponses de ses fils) qui contiennent
    /// le texte cherché, sans tenir compte des majuscules ni des accents, du
    /// plus récent au plus ancien : (rang du message, réponse éventuelle).
    pub fn find_matches(&self) -> Vec<(usize, Option<(EventId, usize)>)> {
        let Some((query, _)) = &self.find else {
            return Vec::new();
        };
        let query = fold(query.trim());
        if query.is_empty() {
            return Vec::new();
        }
        let Some(room) = self.engine.room(self.room_id()) else {
            return Vec::new();
        };
        let only = match &self.pinned {
            Some(Target::Thread(_, root)) => Some(root.clone()),
            _ => None,
        };
        let mut out = Vec::new();
        for (i, message) in room.main().iter().enumerate() {
            if only.as_ref().is_some_and(|r| *r != message.id) {
                continue;
            }
            if only.is_none() && fold(&message.body).contains(&query) {
                out.push((i, None));
            }
            for (r, reply) in room.thread(&message.id).iter().enumerate() {
                if fold(&reply.body).contains(&query) {
                    out.push((i, Some((message.id.clone(), r))));
                }
            }
        }
        out.reverse();
        out
    }

    /// Change le texte cherché et montre le résultat le plus récent.
    pub fn find_edit(&mut self, f: impl FnOnce(&mut String)) {
        if let Some((query, pick)) = &mut self.find {
            f(query);
            *pick = 0;
        }
        self.find_show();
    }

    /// Résultat suivant (plus ancien, `delta` = 1) ou précédent.
    pub fn find_move(&mut self, delta: isize) {
        let len = self.find_matches().len();
        if let Some((_, pick)) = &mut self.find
            && len > 0
        {
            *pick = (*pick as isize + delta).rem_euclid(len as isize) as usize;
        }
        self.find_show();
    }

    /// Sélectionne le résultat courant (dépliant son fil si besoin).
    fn find_show(&mut self) {
        let matches = self.find_matches();
        let Some((_, pick)) = &self.find else { return };
        let Some((i, reply)) = matches.get(*pick).cloned() else {
            return;
        };
        let ui = self.room_ui_mut();
        ui.selected = i;
        ui.follow = true;
        if let Some((root, _)) = &reply {
            ui.expanded.insert(root.clone());
        }
        ui.reply = reply;
    }

    /// `u` : ouvre le lien du message choisi (au choix s'il y en a plusieurs).
    pub fn open_link(&mut self) {
        let Some((target, _)) = self.selected_target() else {
            return;
        };
        let Some(message) = self
            .engine
            .room(self.room_id())
            .and_then(|r| r.find(&target))
        else {
            return;
        };
        let urls = crate::format::urls(&message.body);
        match urls.len() {
            0 => self.status = "Pas de lien dans ce message.".into(),
            1 => self.open_url(&urls[0]),
            _ => self.links = Some(urls),
        }
    }

    /// Ouvre une adresse web dans le navigateur.
    /// Adresse du lien affiché à ce point de l'écran, s'il y en a un.
    pub fn link_at(&self, column: u16, row: u16) -> Option<String> {
        self.geometry
            .links
            .iter()
            .find(|s| s.row == row && column >= s.x && column < s.x + s.width)
            .map(|s| s.url.clone())
    }

    pub fn open_url(&mut self, url: &str) {
        self.links = None;
        self.status = match rex_adapter::open_url(url) {
            Ok(()) => "Lien ouvert dans le navigateur.".into(),
            Err(e) => format!("Lien non ouvert : {e}"),
        };
    }

    /// Réagit avec l'emoji choisi ; s'il y était déjà de ma part, le retire.
    pub fn react_with(&mut self, key: &str) {
        self.reacting = false;
        let Some((target, _)) = self.selected_target() else {
            return;
        };
        let room = self.room_id().clone();
        let me = self.engine.me().clone();
        let mine = self
            .engine
            .room(&room)
            .and_then(|r| r.find(&target))
            .and_then(|m| m.reactions.iter().find(|r| r.key == key))
            .and_then(|r| r.by.iter().find(|(who, _)| *who == me))
            .map(|(_, id)| id.clone());
        let command = match mine {
            Some(reaction) => Command::Unreact { room, reaction },
            None => Command::React {
                room,
                target,
                key: key.to_owned(),
            },
        };
        self.act(Action::Engine(command));
    }

    pub fn start_reply(&mut self) {
        let Some(id) = self.selected_id() else { return };
        if self
            .engine
            .room(self.room_id())
            .and_then(|r| r.find(&id))
            .is_some_and(|m| m.orphan_of.is_some())
        {
            self.status = "Ce message fait partie d'un fil plus ancien : remonte dans l'historique pour y répondre.".into();
            return;
        }
        let room = self.room_id().clone();
        let ui = self.room_ui_mut();
        ui.expanded.insert(id.clone());
        ui.follow = true;
        self.composer = Some(Target::Thread(room, id));
        self.focus = Focus::Timeline;
    }

    pub fn start_room_message(&mut self) {
        // Dans un onglet de fil, on écrit dans le fil.
        if self.pinned_thread().is_some() {
            self.start_reply();
            return;
        }
        self.composer = Some(Target::Room(self.room_id().clone()));
        self.focus = Focus::Timeline;
        self.room_ui_mut().follow = true;
    }

    pub fn composer_edit(&mut self, edit: impl FnOnce(&mut String)) {
        let Some(target) = self.composer.clone() else {
            return;
        };
        let mut text = self.engine.draft(&target).to_owned();
        edit(&mut text);
        self.act(Action::Engine(Command::SetDraft { target, text }));
    }

    pub fn composer_send(&mut self) {
        let Some(target) = self.composer.clone() else {
            return;
        };
        let body = self.engine.draft(&target).to_owned();
        if body.trim().is_empty() {
            self.status = "Message vide.".into();
            return;
        }
        let command = match (&target, self.quoting.take()) {
            (Target::Room(room), Some(reply_to)) => Command::SendReply {
                room: room.clone(),
                body,
                reply_to,
            },
            _ => Command::Send {
                target: target.clone(),
                body,
            },
        };
        self.act(Action::Engine(command));
        if let Target::Room(_) = target {
            self.composer = None;
            self.select_edge(true);
        }
    }

    /// Ctrl+R (relire) / Ctrl+E (réécrire) : envoie tout le brouillon en cours au
    /// modèle embarqué de macOS. Rien ne change tant que la proposition n'est pas
    /// acceptée.
    pub fn start_assist(&mut self, kind: polish::Kind) {
        let Some(target) = self.composer.clone() else {
            return;
        };
        let original = self.engine.draft(&target).to_owned();
        if original.trim().is_empty() {
            self.status = format!("{} : le brouillon est vide.", kind.label());
            return;
        }
        let Some(spawn) = &self.assist_spawn else {
            self.status = format!("{} : indisponible dans cette fenêtre.", kind.label());
            return;
        };
        spawn(kind, original.clone());
        self.status = format!("{} : en cours, sur ce Mac…", kind.label());
        self.assist = Some(Assist::Working {
            kind,
            target,
            original,
        });
    }

    /// Résultat du modèle. Ignoré si la demande a été annulée ; refusé si le
    /// brouillon a changé entre-temps (on n'écrase rien).
    pub fn assist_done(&mut self, result: Result<String, String>) {
        let Some(Assist::Working {
            kind,
            target,
            original,
        }) = self.assist.take()
        else {
            return;
        };
        if self.engine.draft(&target) != original {
            self.status = format!(
                "{} : le brouillon a changé entre-temps, proposition ignorée.",
                kind.label()
            );
            return;
        }
        match result {
            Ok(text) if text.trim().is_empty() => {
                self.status = format!("{} : réponse vide, brouillon inchangé.", kind.label());
            }
            Ok(text) if text == original => {
                self.status = format!("{} : rien à changer.", kind.label());
            }
            Ok(text) => {
                self.status.clear();
                self.assist = Some(Assist::Proposal {
                    kind,
                    target,
                    original,
                    text,
                });
            }
            Err(reason) => {
                self.status = format!("{} : {reason}. Brouillon inchangé.", kind.label());
            }
        }
    }

    /// Entrée : remplace le brouillon par la proposition, s'il n'a pas changé.
    /// Rien n'est envoyé.
    pub fn assist_apply(&mut self) {
        let Some(Assist::Proposal {
            kind,
            target,
            original,
            text,
        }) = self.assist.take()
        else {
            return;
        };
        if self.engine.draft(&target) != original {
            self.status = format!(
                "{} : le brouillon a changé, rien n'est remplacé.",
                kind.label()
            );
            return;
        }
        self.act(Action::Engine(Command::SetDraft { target, text }));
        self.status = format!("{} : appliqué. Entrée pour envoyer.", kind.label());
    }

    /// Échap : abandonne la demande ou la proposition ; le brouillon reste intact.
    pub fn assist_cancel(&mut self) {
        if let Some(Assist::Working { kind, .. } | Assist::Proposal { kind, .. }) =
            self.assist.take()
        {
            self.status = format!("{} : annulé, brouillon inchangé.", kind.label());
        }
    }

    pub fn composer_close(&mut self) {
        self.composer = None;
        self.quoting = None;
    }

    /// `R` : répondre au message choisi en le citant, dans le salon (hors fil).
    pub fn start_quote(&mut self) {
        let Some((target, _)) = self.selected_target() else {
            return;
        };
        self.start_room_message();
        if self.composer.is_some() {
            self.quoting = Some(target);
        }
    }

    /// Fil non lu suivant : le déplie et le place en haut de la vue.
    pub fn next_unread_thread(&mut self) {
        if self.pinned_thread().is_some() {
            return;
        }
        let Some(room) = self.engine.room(self.room_id()) else {
            return;
        };
        let len = room.main().len();
        let start = self.room_ui().selected;
        let found = (1..=len)
            .map(|k| (start + k) % len)
            .find(|&i| room.unread_in_thread(&room.main()[i].id) > 0);
        let Some(i) = found else {
            self.status = "Aucun fil non lu dans ce salon.".into();
            return;
        };
        let id = room.main()[i].id.clone();
        let ui = self.room_ui_mut();
        ui.back = Some((ui.selected, ui.anchor));
        ui.selected = i;
        ui.expanded.insert(id);
        ui.scroll_to = Some(i);
        ui.follow = true;
        self.focus = Focus::Timeline;
        self.status = "b : revenir au point de lecture précédent.".into();
    }

    pub fn go_back(&mut self) {
        let ui = self.room_ui_mut();
        match ui.back.take() {
            Some((selected, anchor)) => {
                ui.selected = selected;
                ui.anchor = anchor;
                ui.follow = true;
            }
            None => self.status = "Pas de point de lecture précédent.".into(),
        }
    }

    pub fn click(&mut self, column: u16, row: u16) {
        let rooms = self.geometry.rooms_inner;
        if rooms.contains((column, row).into()) {
            self.focus = Focus::Rooms;
            let rank = self.geometry.rooms_scroll + usize::from(row - rooms.y) / 3;
            if let Some(room) = self.visible_rooms().into_iter().nth(rank)
                && let Some(index) = self.rooms.iter().position(|r| *r == room.id)
            {
                self.search = None;
                self.select_room(index);
            }
            return;
        }
        let timeline = self.geometry.timeline_inner;
        if !timeline.contains((column, row).into()) {
            return;
        }
        // Un clic sur un lien l'ouvre dans le navigateur.
        if let Some(url) = self.link_at(column, row) {
            self.open_url(&url);
            return;
        }
        self.focus = Focus::Timeline;
        let line = self.geometry.scroll + usize::from(row - timeline.y);
        match self.geometry.kinds.get(line).copied() {
            Some(LineKind::Header(i) | LineKind::Body(i)) => {
                let ui = self.room_ui_mut();
                ui.selected = i;
            }
            Some(LineKind::Reply(i, r) | LineKind::ReplyBody(i, r)) => {
                let root = self
                    .engine
                    .room(self.room_id())
                    .and_then(|room| room.main().get(i))
                    .map(|m| m.id.clone());
                let ui = self.room_ui_mut();
                ui.selected = i;
                ui.reply = root.map(|root| (root, r));
            }
            Some(LineKind::Summary(i) | LineKind::Preview(i)) => {
                self.room_ui_mut().selected = i;
                self.toggle_thread();
            }
            Some(LineKind::Earlier(i)) => self.show_earlier(i, false),
            _ => {}
        }
    }

    /// Clic droit : choisit ce qui est sous le pointeur (salon ou message),
    /// puis ouvre le menu de ce qu'on peut en faire.
    pub fn right_click(&mut self, column: u16, row: u16) {
        self.menu = None;
        let on_room = self.geometry.rooms_inner.contains((column, row).into());
        let on_message = self.geometry.timeline_inner.contains((column, row).into())
            && matches!(
                self.geometry
                    .kinds
                    .get(
                        self.geometry.scroll
                            + usize::from(row.saturating_sub(self.geometry.timeline_inner.y))
                    )
                    .copied(),
                Some(
                    LineKind::Header(_)
                        | LineKind::Body(_)
                        | LineKind::Reply(..)
                        | LineKind::ReplyBody(..)
                        | LineKind::Summary(_)
                        | LineKind::Preview(_)
                )
            );
        if !on_room && !on_message {
            return;
        }
        // Le clic droit sur l'aperçu d'un fil le choisit sans le déplier.
        let line =
            self.geometry.scroll + usize::from(row.saturating_sub(self.geometry.timeline_inner.y));
        match self.geometry.kinds.get(line).copied() {
            Some(LineKind::Summary(i) | LineKind::Preview(i)) if on_message => {
                self.focus = Focus::Timeline;
                let ui = self.room_ui_mut();
                ui.selected = i;
                ui.reply = None;
            }
            _ => self.click(column, row),
        }
        let items = if on_room {
            self.room_menu()
        } else {
            self.message_menu()
        };
        if !items.is_empty() {
            self.menu = Some(Menu {
                column,
                row,
                items,
                pick: 0,
            });
        }
    }

    fn room_menu(&self) -> Vec<(String, MenuAction)> {
        let Some(room) = self.engine.room(self.room_id()) else {
            return Vec::new();
        };
        if room.invite.is_some() {
            return vec![
                ("Accepter l'invitation".into(), MenuAction::AcceptInvite),
                ("Refuser l'invitation".into(), MenuAction::DeclineInvite),
            ];
        }
        vec![
            ("Ouvrir".into(), MenuAction::OpenRoom),
            ("Ouvrir dans un onglet Rex".into(), MenuAction::RoomTab),
            (
                "Onglet Rex sans basculer".into(),
                MenuAction::RoomTabBackground,
            ),
            ("Membres…".into(), MenuAction::Members),
        ]
        .into_iter()
        .chain(
            room.can_topic
                .then(|| ("Changer le sujet…".to_owned(), MenuAction::Topic)),
        )
        .chain((room.video || !room.call.is_empty()).then(|| {
            (
                "Rejoindre l'appel dans le navigateur".to_owned(),
                MenuAction::JoinCall,
            )
        }))
        .chain([(
            if room.muted {
                "Rétablir les alertes".into()
            } else {
                "Couper les alertes".into()
            },
            MenuAction::Mute,
        )])
        .collect()
    }

    fn message_menu(&self) -> Vec<(String, MenuAction)> {
        let Some((target, root)) = self.selected_target() else {
            return Vec::new();
        };
        let Some(room) = self.engine.room(self.room_id()) else {
            return Vec::new();
        };
        let Some(message) = room.find(&target) else {
            return Vec::new();
        };
        let mine = message.sender == *self.engine.me();
        let mut items = Vec::new();
        // Jamais envoyé : rien d'autre à en faire que le renvoyer ou l'abandonner.
        if message.failed {
            items.push(("Renvoyer".into(), MenuAction::Resend));
            if !message.body.is_empty() {
                items.push(("Copier le texte".into(), MenuAction::Copy));
            }
            items.push(("Abandonner ce message".into(), MenuAction::Discard));
            return items;
        }
        let thread_root = root.clone().unwrap_or_else(|| target.clone());
        if root.is_none() && !room.thread(&target).is_empty() {
            let open = self.room_ui().expanded.contains(&target);
            items.push((
                if open {
                    "Replier le fil"
                } else {
                    "Déplier le fil"
                }
                .into(),
                MenuAction::ToggleThread,
            ));
            if open && self.room_ui().thread_start(room, &target) > 0 {
                items.push(("Voir tout le fil".into(), MenuAction::WholeThread));
            }
        }
        if !message.redacted {
            items.push(("Répondre dans le fil".into(), MenuAction::ReplyThread));
            if root.is_none() {
                items.push(("Répondre en citant".into(), MenuAction::Quote));
            }
            items.push(("Réagir…".into(), MenuAction::React));
            if !message.body.is_empty() {
                items.push(("Copier le texte".into(), MenuAction::Copy));
            }
            if !crate::format::urls(&message.body).is_empty() {
                items.push(("Ouvrir le lien".into(), MenuAction::OpenLink));
            }
            if message.attachment.is_some() {
                items.push(("Ouvrir la pièce jointe".into(), MenuAction::Download));
            }
        }
        if !matches!(&self.pinned, Some(Target::Thread(_, r)) if *r == thread_root) {
            items.push(("Fil dans un onglet Rex".into(), MenuAction::ThreadTab));
        }
        if mine && !message.redacted && !message.pending {
            items.push(("Modifier".into(), MenuAction::Edit));
        }
        if !message.redacted && (mine || room.moderator) {
            items.push(("Supprimer…".into(), MenuAction::Delete));
        }
        items
    }

    pub fn menu_move(&mut self, delta: isize) {
        if let Some(menu) = &mut self.menu {
            let len = menu.items.len() as isize;
            menu.pick = (menu.pick as isize + delta).rem_euclid(len.max(1)) as usize;
        }
    }

    /// Entrée choisie (`index`, sinon celle en surbrillance) : l'exécute.
    pub fn menu_run(&mut self, index: Option<usize>) {
        let Some(menu) = self.menu.take() else { return };
        let Some((_, action)) = menu.items.get(index.unwrap_or(menu.pick)).cloned() else {
            return;
        };
        match action {
            MenuAction::ToggleThread => self.toggle_thread(),
            MenuAction::WholeThread => self.show_earlier(self.room_ui().selected, true),
            MenuAction::Topic => self.start_topic(),
            MenuAction::Resend => self.resend(),
            MenuAction::Discard => self.discard(),
            MenuAction::ReplyThread => self.start_reply(),
            MenuAction::Quote => self.start_quote(),
            MenuAction::React => self.start_react(),
            MenuAction::Copy => self.yank(),
            MenuAction::OpenLink => self.open_link(),
            MenuAction::Download => self.download_selected(),
            MenuAction::Edit => self.start_edit(),
            MenuAction::Delete => self.start_delete(),
            MenuAction::ThreadTab => self.open_in_rex(true, true),
            MenuAction::OpenRoom => self.focus = Focus::Timeline,
            MenuAction::RoomTab => self.open_in_rex(false, true),
            MenuAction::RoomTabBackground => self.open_in_rex(false, false),
            MenuAction::Mute => self.toggle_mute(),
            MenuAction::Members => self.start_members(),
            MenuAction::JoinCall => self.join_call(),
            MenuAction::AcceptInvite => self.answer_invite(true),
            MenuAction::DeclineInvite => self.answer_invite(false),
        }
    }

    /// Marque comme lu ce qui est visible à l'écran. Renvoie vrai si l'état a changé.
    /// Un fil replié n'est pas lu : seules ses réponses affichées le sont.
    pub fn mark_visible(&mut self) -> bool {
        let Some(room) = self.engine.room(self.room_id()) else {
            return false;
        };
        let height = usize::from(self.geometry.timeline_inner.height);
        let start = self.geometry.scroll.min(self.geometry.kinds.len());
        let end = (start + height).min(self.geometry.kinds.len());
        let mut last_main = None;
        let mut last_reply: HashMap<usize, usize> = HashMap::new();
        for kind in &self.geometry.kinds[start..end] {
            match *kind {
                LineKind::Header(i) => last_main = last_main.max(Some(i)),
                LineKind::Reply(i, r) => {
                    let entry = last_reply.entry(i).or_insert(r);
                    *entry = (*entry).max(r);
                }
                _ => {}
            }
        }
        let mut marks = Vec::new();
        if let Some(i) = last_main.filter(|&i| !room.is_main_read(i)) {
            marks.push((Target::Room(room.id.clone()), room.main()[i].id.clone()));
        }
        for (i, r) in last_reply {
            let root = &room.main()[i].id;
            if !room.is_reply_read(root, r) {
                let reply = room.thread(root)[r].id.clone();
                marks.push((Target::Thread(room.id.clone(), root.clone()), reply));
            }
        }
        let changed = !marks.is_empty();
        let fresh = self.fresh_visible(start, end);
        self.room_ui_mut().fresh.extend(fresh);
        for (target, up_to) in marks {
            self.act(Action::Engine(Command::MarkRead { target, up_to }));
        }
        changed
    }

    /// Messages non lus parmi les lignes visibles [start, end).
    fn fresh_visible(&self, start: usize, end: usize) -> Vec<EventId> {
        let Some(room) = self.engine.room(self.room_id()) else {
            return Vec::new();
        };
        self.geometry.kinds[start..end]
            .iter()
            .filter_map(|kind| match *kind {
                LineKind::Header(i) if !room.is_main_read(i) => Some(room.main()[i].id.clone()),
                LineKind::Reply(i, r) => {
                    let root = &room.main()[i].id;
                    (!room.is_reply_read(root, r)).then(|| room.thread(root)[r].id.clone())
                }
                _ => None,
            })
            .collect()
    }

    pub fn demo_late_reply(&mut self) {
        self.act(Action::DemoLateReply);
        self.status = "Démo : réponse tardive reçue dans le fil de la question du salon A.".into();
    }

    pub fn demo_new_message(&mut self) {
        let room = self.room_id().clone();
        self.act(Action::DemoNewMessage(room));
        self.status = "Démo : nouveau message reçu dans ce salon.".into();
    }

    /// Ouvre le salon, ou le fil du message sélectionné, dans un onglet Rex.
    pub fn open_in_rex(&mut self, thread: bool, switch: bool) {
        let target = match (thread, self.selected_id()) {
            (true, Some(root)) => Target::Thread(self.room_id().clone(), root),
            _ => Target::Room(self.room_id().clone()),
        };
        let command = match std::env::current_exe() {
            Ok(exe) => vec![
                exe.to_string_lossy().into_owned(),
                "--open".to_owned(),
                target.to_address(),
            ],
            Err(e) => {
                self.status = format!("Exécutable introuvable : {e}");
                return;
            }
        };
        self.status = match rex_adapter::open(&target, &command, switch) {
            Ok(rex_adapter::Opened::Created) if switch => format!("Onglet Rex créé : {target}"),
            Ok(rex_adapter::Opened::Created) => {
                format!("Onglet Rex créé en arrière-plan : {target}")
            }
            Ok(rex_adapter::Opened::Focused) => {
                format!("Onglet Rex déjà ouvert, sélectionné : {target}")
            }
            Ok(rex_adapter::Opened::AlreadyOpen) => format!("Onglet Rex déjà ouvert : {target}"),
            Err(e) => format!("Rex : {e}"),
        };
    }
}
/// Minuscules sans accents, pour comparer des noms : « Équipe » → « equipe ».
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
            'ç' => 'c',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' | 'ì' => 'i',
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ÿ' | 'ý' => 'y',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Chemin tapé ou glissé dans le terminal : guillemets, espaces échappés
/// (« \ ») et « ~ » au début. `None` si rien n'est tapé.
pub fn clean_path(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let text = text
        .strip_prefix('\'')
        .and_then(|t| t.strip_suffix('\''))
        .or_else(|| text.strip_prefix('"').and_then(|t| t.strip_suffix('"')))
        .unwrap_or(text);
    let mut path = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                path.push(next);
            }
        } else {
            path.push(c);
        }
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        path = format!("{}/{rest}", home.to_string_lossy());
    }
    Some(path)
}
