//! Moteur partagé du jalon 1.
//!
//! Un seul processus détient le moteur ([`serve`]) ; chaque fenêtre Rex en est
//! un client ([`Client`]). Ils échangent des lignes JSON sur une socket Unix
//! réservée au compte (dossier 0700, socket 0600), sans aucune écoute réseau.
//!
//! - client → moteur : [`Request`], numérotée (`seq`) ;
//! - moteur → client : [`Update`], l'état complet après chaque changement, avec
//!   le numéro de la dernière requête de ce client déjà appliquée (`ack`).
//!
//! Le client applique ses propres commandes tout de suite (réponse immédiate à
//! la frappe) et n'adopte un état du moteur qu'une fois toutes ses requêtes
//! prises en compte : une frappe rapide ne peut pas être effacée par un état
//! plus ancien.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{Command, Engine, EventId, RoomId, demo};
use serde::{Deserialize, Serialize};

/// Délai avant l'arrêt du moteur quand plus aucune fenêtre n'est connectée :
/// court pour la maquette ; long avec un vrai serveur, pour qu'une fenêtre
/// rouverte retrouve tout de suite ses salons (la synchronisation continue).
const IDLE_EXIT: Duration = Duration::from_secs(3);
const IDLE_EXIT_LIVE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Engine(Command),
    /// Démo : une réponse tardive arrive dans le fil de la question du salon A.
    DemoLateReply,
    /// Démo : un nouveau message arrive dans ce salon.
    DemoNewMessage(RoomId),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub seq: u64,
    pub action: Action,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Update {
    pub ack: u64,
    pub engine: Engine,
}

/// Chemin de la socket : `$MX_ENGINE_SOCKET`, sinon un dossier propre au compte
/// dans le dossier temporaire de l'utilisateur.
pub fn socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("MX_ENGINE_SOCKET") {
        return PathBuf::from(path);
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    std::env::temp_dir()
        .join(format!("matrix-terminal-client-{user}"))
        .join("engine.sock")
}

/// Socket du mode réel. Dans un dossier durable : macOS efface du dossier
/// temporaire ce qui n'a pas servi depuis trois jours, or le moteur résident
/// tourne bien plus longtemps.
pub fn live_socket_path() -> PathBuf {
    if std::env::var_os("MX_ENGINE_SOCKET").is_none()
        && let Some(home) = std::env::var_os("HOME")
    {
        let path = PathBuf::from(home)
            .join("Library/Application Support/matrix-terminal-client/live.sock");
        // Limite de macOS pour le chemin d'une socket : 104 octets.
        if path.as_os_str().len() < 100 {
            return path;
        }
    }
    socket_path().with_file_name("live.sock")
}

/// Verrou d'un moteur : un seul par socket. Il tient tant que le processus vit
/// (le système le libère même après un plantage). `None` : déjà pris.
fn engine_lock(path: &Path, wait: bool) -> std::io::Result<Option<std::fs::File>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    let mode = if wait {
        libc::LOCK_EX
    } else {
        libc::LOCK_EX | libc::LOCK_NB
    };
    loop {
        // SAFETY : descripteur ouvert, tenu par `file`.
        if unsafe { libc::flock(file.as_raw_fd(), mode) } == 0 {
            return Ok(Some(file));
        }
        let error = std::io::Error::last_os_error();
        match error.kind() {
            std::io::ErrorKind::Interrupted => {}
            std::io::ErrorKind::WouldBlock => return Ok(None),
            _ => return Err(error),
        }
    }
}

/// Fichier où la fenêtre principale note son bloc Rex, pour que les onglets
/// puissent y revenir.
pub fn main_block_file() -> PathBuf {
    socket_path().with_file_name("main-block")
}

/// Commandes transmises au serveur Matrix (mode réel), avec l'identifiant local
/// du message affiché quand c'est un envoi.
pub type Outbox = Box<dyn Fn(&Command, Option<&EventId>) + Send>;

/// État du moteur partagé : fictif (démo) ou relié à un vrai serveur.
pub struct Host {
    pub engine: Engine,
    question: Option<EventId>,
    demo_count: u32,
    outbox: Option<Outbox>,
    idle_exit: Duration,
}

impl Host {
    pub fn demo() -> Self {
        let (engine, question) = demo::engine();
        Host {
            engine,
            question: Some(question),
            demo_count: 0,
            outbox: None,
            idle_exit: IDLE_EXIT,
        }
    }

    /// Moteur relié à un serveur : il part vide, la synchronisation le remplit
    /// (par [`Feed`]) et les envois partent par `outbox`.
    pub fn live(mut engine: Engine, outbox: Outbox) -> Self {
        engine.set_loading(true);
        Host {
            engine,
            question: None,
            demo_count: 0,
            outbox: Some(outbox),
            idle_exit: IDLE_EXIT_LIVE,
        }
    }

    pub fn handle(&mut self, action: &Action) {
        match action {
            Action::Engine(command) => {
                // Appliqué tout de suite (écho local), puis transmis au serveur.
                let done = self.engine.submit(command);
                match (done, &self.outbox) {
                    (Ok(local), Some(outbox)) => outbox(command, local.as_ref()),
                    // Maquette : pas de serveur à attendre.
                    (Ok(Some(id)), None) => {
                        if let Command::Send { target, .. } | Command::SendFile { target, .. } =
                            command
                        {
                            self.engine.confirm_sent(target.room(), &id, &id);
                        } else if let Command::SendReply { room, .. } = command {
                            self.engine.confirm_sent(room, &id, &id);
                        }
                    }
                    _ => {}
                }
            }
            Action::DemoLateReply => {
                if let Some(question) = &self.question {
                    demo::late_reply(&mut self.engine, question, self.demo_count);
                    self.demo_count += 1;
                }
            }
            Action::DemoNewMessage(room) => {
                if self.question.is_some() {
                    demo::new_message(&mut self.engine, room, self.demo_count);
                    self.demo_count += 1;
                }
            }
        }
    }
}

/// Accès au moteur partagé pour ce qui arrive d'ailleurs que des fenêtres (la
/// synchronisation Matrix) : chaque changement est diffusé à toutes.
#[derive(Clone)]
pub struct Feed(Arc<Mutex<Shared>>);

impl Feed {
    pub fn update(&self, f: impl FnOnce(&mut Engine)) {
        let Ok(mut s) = self.0.lock() else { return };
        let before = s.host.engine.revision();
        f(&mut s.host.engine);
        if s.host.engine.revision() != before {
            broadcast(&mut s, u64::MAX, true);
        }
    }
}

struct Peer {
    writer: UnixStream,
    ack: u64,
}

struct Shared {
    host: Host,
    peers: HashMap<u64, Peer>,
    next_peer: u64,
}

/// Lance le moteur partagé sur `path` et sert les fenêtres jusqu'à ce qu'aucune
/// ne soit plus connectée depuis [`IDLE_EXIT`]. `make` fournit l'état de départ
/// et reçoit un [`Feed`] pour les mises à jour venues du serveur.
pub fn serve(path: &Path, make: impl FnOnce(Feed) -> Host) -> std::io::Result<()> {
    serve_with(path, false, make)
}

/// Comme [`serve`] ; `resident` (moteur lancé par launchd à l'ouverture de
/// session) : ne s'arrête jamais faute de fenêtre, et attend son tour si un
/// autre moteur occupe déjà la socket.
pub fn serve_with(
    path: &Path,
    resident: bool,
    make: impl FnOnce(Feed) -> Host,
) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    // Un moteur tourne déjà : le résident prend le relais dès son arrêt.
    let Some(_lock) = engine_lock(path, resident)? else {
        return Ok(());
    };
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;

    let shared = Arc::new(Mutex::new(Shared {
        host: Host::live(
            Engine::new(engine::UserId(String::new()), ""),
            Box::new(|_, _| {}),
        ),
        peers: HashMap::new(),
        next_peer: 0,
    }));
    let host = make(Feed(Arc::clone(&shared)));
    if let Ok(mut s) = shared.lock() {
        s.host = host;
    }
    if !resident {
        watch_idle(Arc::clone(&shared), path.to_owned());
    }

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || serve_peer(&shared, stream));
    }
    Ok(())
}

/// Arrête le moteur quand aucune fenêtre n'est connectée pendant [`IDLE_EXIT`].
fn watch_idle(shared: Arc<Mutex<Shared>>, path: PathBuf) {
    std::thread::spawn(move || {
        let mut idle = Duration::ZERO;
        let step = Duration::from_millis(500);
        loop {
            std::thread::sleep(step);
            let (empty, limit) = shared
                .lock()
                .map(|s| (s.peers.is_empty(), s.host.idle_exit))
                .unwrap_or((true, IDLE_EXIT));
            idle = if empty { idle + step } else { Duration::ZERO };
            if idle >= limit {
                let _ = std::fs::remove_file(&path);
                std::process::exit(0);
            }
        }
    });
}

fn serve_peer(shared: &Mutex<Shared>, stream: UnixStream) {
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    // Une fenêtre figée ne doit pas bloquer le moteur : au-delà, elle est
    // déconnectée, et se reconnecte quand elle revient.
    let _ = writer.set_write_timeout(Some(Duration::from_secs(2)));
    let id = {
        let Ok(mut s) = shared.lock() else { return };
        let id = s.next_peer;
        s.next_peer += 1;
        s.peers.insert(id, Peer { writer, ack: 0 });
        // État initial pour ce client.
        let update = Update {
            ack: 0,
            engine: s.host.engine.clone(),
        };
        if let Some(peer) = s.peers.get_mut(&id)
            && send_line(&mut peer.writer, &update).is_err()
        {
            s.peers.remove(&id);
            return;
        }
        id
    };
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            continue;
        };
        let Ok(mut s) = shared.lock() else { break };
        let before = s.host.engine.revision();
        s.host.handle(&request.action);
        if let Some(peer) = s.peers.get_mut(&id) {
            peer.ack = request.seq;
        }
        let changed = s.host.engine.revision() != before;
        broadcast(&mut s, id, changed);
    }
    if let Ok(mut s) = shared.lock() {
        s.peers.remove(&id);
    }
}

/// Envoie l'état à tous les clients si l'état a changé, sinon le seul accusé de
/// réception à l'auteur de la requête.
fn broadcast(s: &mut Shared, author: u64, changed: bool) {
    let engine = s.host.engine.clone();
    let mut dead = Vec::new();
    for (&id, peer) in s.peers.iter_mut() {
        if !changed && id != author {
            continue;
        }
        let update = Update {
            ack: peer.ack,
            engine: engine.clone(),
        };
        if send_line(&mut peer.writer, &update).is_err() {
            dead.push(id);
        }
    }
    for id in dead {
        if let Some(peer) = s.peers.remove(&id) {
            let _ = peer.writer.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn send_line<T: Serialize>(writer: &mut UnixStream, value: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).map_err(std::io::Error::other)?;
    line.push('\n');
    writer.write_all(line.as_bytes())
}

/// Ce qu'une fenêtre reçoit du moteur.
#[derive(Clone, Debug)]
pub enum Incoming {
    Update(Box<Update>),
    /// Moteur arrêté : la fenêtre se reconnecte toute seule.
    Lost,
    /// Le moteur revenu n'a plus le même format : il faut relancer la fenêtre.
    Outdated,
}

/// Connexion d'une fenêtre au moteur partagé. Si le moteur redémarre, elle se
/// reconnecte et lui remet les actions faites entre-temps.
pub struct Client {
    wire: Arc<Mutex<Wire>>,
}

struct Wire {
    writer: UnixStream,
    seq: u64,
    connected: bool,
    /// Actions faites pendant l'absence du moteur, dans l'ordre.
    backlog: Vec<Action>,
}

impl Wire {
    fn send(&mut self, action: Action) -> bool {
        if self.connected {
            let request = Request {
                seq: self.seq + 1,
                action,
            };
            if send_line(&mut self.writer, &request).is_ok() {
                self.seq += 1;
                return true;
            }
            self.connected = false;
            self.keep(request.action);
        } else {
            self.keep(action);
        }
        false
    }

    fn keep(&mut self, action: Action) {
        // D'un brouillon, seule la dernière version compte.
        if let Action::Engine(Command::SetDraft { target, .. }) = &action
            && let Some(Action::Engine(Command::SetDraft { target: last, .. })) =
                self.backlog.last()
            && last == target
        {
            self.backlog.pop();
        }
        self.backlog.push(action);
    }

    /// Nouveau moteur prêt : numérotation neuve, puis les actions en attente.
    fn restore(&mut self, writer: UnixStream) {
        self.writer = writer;
        self.seq = 0;
        self.connected = true;
        for action in std::mem::take(&mut self.backlog) {
            self.send(action);
        }
    }
}

/// Pause entre deux tentatives de reconnexion.
const RETRY: Duration = Duration::from_millis(200);
/// Absence au bout de laquelle la fenêtre relance elle-même le moteur.
const RESTART_AFTER: Duration = Duration::from_secs(4);

impl Client {
    /// Se connecte au moteur, en le démarrant au besoin avec `start` (commande
    /// qui lance [`serve`]). Ce qui arrive ensuite est transmis à `updates` via
    /// `wrap`. Renvoie le client et l'état initial.
    pub fn connect<E: Send + 'static>(
        path: &Path,
        start: &[String],
        updates: Sender<E>,
        wrap: fn(Incoming) -> E,
    ) -> std::io::Result<(Client, Engine)> {
        let stream = match UnixStream::connect(path) {
            Ok(stream) => stream,
            Err(_) => {
                spawn_server(start)?;
                wait_for(path)?
            }
        };
        let writer = stream.try_clone()?;
        let mut reader = BufReader::new(stream);
        let first = read_update(&mut reader)?;
        let wire = Arc::new(Mutex::new(Wire {
            writer,
            seq: 0,
            connected: true,
            backlog: Vec::new(),
        }));
        let shared = Arc::clone(&wire);
        let (path, start) = (path.to_owned(), start.to_vec());
        std::thread::spawn(move || {
            loop {
                while let Ok(update) = read_update(&mut reader) {
                    if updates
                        .send(wrap(Incoming::Update(Box::new(update))))
                        .is_err()
                    {
                        return;
                    }
                }
                if let Ok(mut w) = shared.lock() {
                    w.connected = false;
                }
                if updates.send(wrap(Incoming::Lost)).is_err() {
                    return;
                }
                match reconnect(&path, &start) {
                    Some((again, writer, update)) => {
                        reader = again;
                        if let Ok(mut w) = shared.lock() {
                            w.restore(writer);
                        }
                        if updates
                            .send(wrap(Incoming::Update(Box::new(update))))
                            .is_err()
                        {
                            return;
                        }
                    }
                    None => {
                        let _ = updates.send(wrap(Incoming::Outdated));
                        return;
                    }
                }
            }
        });
        Ok((Client { wire }, first.engine))
    }

    /// Envoie une action. Faux si le moteur est absent : elle est gardée et
    /// partira à son retour.
    pub fn send(&mut self, action: Action) -> bool {
        self.wire.lock().is_ok_and(|mut w| w.send(action))
    }

    /// Numéro de la dernière requête envoyée.
    pub fn last_seq(&self) -> u64 {
        self.wire.lock().map(|w| w.seq).unwrap_or(0)
    }
}

type Reader = BufReader<UnixStream>;

/// Prochain état envoyé par le moteur ; `InvalidData` : format inconnu.
fn read_update(reader: &mut Reader) -> std::io::Result<Update> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    serde_json::from_str(&line).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Attend le retour du moteur, salons chargés. `None` : format incompatible.
fn reconnect(path: &Path, start: &[String]) -> Option<(Reader, UnixStream, Update)> {
    let mut away = Duration::ZERO;
    loop {
        if let Ok(stream) = UnixStream::connect(path)
            && let Ok(writer) = stream.try_clone()
        {
            let mut reader = BufReader::new(stream);
            loop {
                match read_update(&mut reader) {
                    Ok(update) if !update.engine.loading() => {
                        return Some((reader, writer, update));
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return None,
                    Err(_) => break,
                }
            }
        }
        std::thread::sleep(RETRY);
        away += RETRY;
        if away >= RESTART_AFTER {
            let _ = spawn_server(start);
            away = Duration::ZERO;
        }
    }
}

/// Démarre le moteur détaché du terminal (son propre groupe de processus).
fn spawn_server(start: &[String]) -> std::io::Result<()> {
    let (program, args) = start
        .split_first()
        .ok_or_else(|| std::io::Error::other("commande du moteur vide"))?;
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()?;
    Ok(())
}

fn wait_for(path: &Path) -> std::io::Result<UnixStream> {
    let mut last = None;
    for _ in 0..125 {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("moteur injoignable")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::Target;
    use std::sync::mpsc;

    fn update_of(incoming: Incoming) -> Update {
        match incoming {
            Incoming::Update(update) => *update,
            other => panic!("{other:?}"),
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn un_seul_moteur_a_la_fois() {
        let dir = folder("link-verrou");
        let path = dir.join("engine.sock");
        let held = engine_lock(&path, false).unwrap().expect("libre");
        // Le second s'efface aussitôt, sans toucher à la socket.
        serve(&path, |_| panic!("deuxième moteur")).unwrap();
        drop(held);
        // Attend : un processus lancé au même instant par un autre test peut
        // garder le verrou jusqu'à son démarrage.
        assert!(engine_lock(&path, true).unwrap().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn la_fenetre_retrouve_le_moteur_et_lui_remet_ses_actions() {
        let dir = folder("link-reprise");
        let path = dir.join("engine.sock");
        let state = |loading: bool| {
            let mut engine = Host::demo().engine;
            engine.set_loading(loading);
            Update { ack: 0, engine }
        };
        // Premier moteur : un état, puis il s'arrête.
        let listener = UnixListener::bind(&path).unwrap();
        let first = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            send_line(&mut peer, &state(false)).unwrap();
        });
        let (tx, rx) = mpsc::channel();
        let (mut client, engine) =
            Client::connect(&path, &["false".into()], tx, |i| i).expect("client");
        first.join().unwrap();
        let wait = Duration::from_secs(5);
        assert!(matches!(rx.recv_timeout(wait), Ok(Incoming::Lost)));
        let target = Target::Room(engine.rooms()[0].id.clone());
        let draft = |text: &str| {
            Action::Engine(Command::SetDraft {
                target: target.clone(),
                text: text.into(),
            })
        };
        assert!(!client.send(draft("bon")));
        assert!(!client.send(draft("bonjour")));
        // Second moteur : encore en chargement, puis prêt.
        std::fs::remove_file(&path).unwrap();
        let listener = UnixListener::bind(&path).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        send_line(&mut peer, &state(true)).unwrap();
        send_line(&mut peer, &state(false)).unwrap();
        let mut line = String::new();
        BufReader::new(peer).read_line(&mut line).unwrap();
        let request: Request = serde_json::from_str(&line).unwrap();
        assert_eq!(request.seq, 1);
        assert!(matches!(
            request.action,
            Action::Engine(Command::SetDraft { text, .. }) if text == "bonjour"
        ));
        let Ok(Incoming::Update(update)) = rx.recv_timeout(wait) else {
            panic!("état du nouveau moteur attendu");
        };
        assert!(!update.engine.loading());
        assert_eq!(client.last_seq(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deux_fenetres_partagent_brouillon_et_envoi() {
        let dir = std::env::temp_dir().join(format!("link-test-{}", std::process::id()));
        let path = dir.join("engine.sock");
        let server_path = path.clone();
        std::thread::spawn(move || serve(&server_path, |_| Host::demo()));
        let (tx_a, rx_a) = mpsc::channel();
        let (tx_b, rx_b) = mpsc::channel();
        let (mut a, engine_a) =
            Client::connect(&path, &["false".into()], tx_a, update_of).expect("client A");
        let (_b, _) = Client::connect(&path, &["false".into()], tx_b, update_of).expect("client B");

        let room = engine_a.rooms()[0].id.clone();
        let target = Target::Room(room.clone());
        a.send(Action::Engine(Command::SetDraft {
            target: target.clone(),
            text: "brouillon partagé".into(),
        }));
        let update = rx_b.recv_timeout(Duration::from_secs(2)).expect("B reçoit");
        assert_eq!(update.engine.draft(&target), "brouillon partagé");
        let mine = rx_a.recv_timeout(Duration::from_secs(2)).expect("A reçoit");
        assert_eq!(mine.ack, 1);

        let before = update.engine.room(&room).unwrap().main().len();
        a.send(Action::Engine(Command::Send {
            target: target.clone(),
            body: "bonjour".into(),
        }));
        let update = rx_b
            .recv_timeout(Duration::from_secs(2))
            .expect("B reçoit l'envoi");
        assert_eq!(update.engine.room(&room).unwrap().main().len(), before + 1);
        assert_eq!(update.engine.draft(&target), "");
        let _ = std::fs::remove_dir_all(dir);
    }
}
