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
    pub fn live(engine: Engine, outbox: Outbox) -> Self {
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
                if let (Ok(local), Some(outbox)) = (done, &self.outbox) {
                    outbox(command, local.as_ref());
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
    while UnixStream::connect(path).is_ok() {
        // Un moteur tourne déjà : le résident prendra le relais à son arrêt.
        if !resident {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(15));
    }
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
        s.peers.remove(&id);
    }
}

fn send_line<T: Serialize>(writer: &mut UnixStream, value: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).map_err(std::io::Error::other)?;
    line.push('\n');
    writer.write_all(line.as_bytes())
}

/// Connexion d'une fenêtre au moteur partagé.
pub struct Client {
    writer: UnixStream,
    seq: u64,
}

impl Client {
    /// Se connecte au moteur, en le démarrant au besoin avec `start` (commande
    /// qui lance [`serve`]). Les états reçus sont transmis à `updates` via
    /// `wrap`. Renvoie le client et l'état initial.
    pub fn connect<E: Send + 'static>(
        path: &Path,
        start: &[String],
        updates: Sender<E>,
        wrap: fn(Update) -> E,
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
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let first: Update = serde_json::from_str(&line).map_err(std::io::Error::other)?;
        std::thread::spawn(move || {
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if let Ok(update) = serde_json::from_str::<Update>(&line)
                    && updates.send(wrap(update)).is_err()
                {
                    break;
                }
            }
        });
        Ok((Client { writer, seq: 0 }, first.engine))
    }

    /// Envoie une action ; renvoie son numéro.
    pub fn send(&mut self, action: Action) -> std::io::Result<u64> {
        self.seq += 1;
        send_line(
            &mut self.writer,
            &Request {
                seq: self.seq,
                action,
            },
        )?;
        Ok(self.seq)
    }

    /// Numéro de la dernière requête envoyée.
    pub fn last_seq(&self) -> u64 {
        self.seq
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
    for _ in 0..50 {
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

    #[test]
    fn deux_fenetres_partagent_brouillon_et_envoi() {
        let dir = std::env::temp_dir().join(format!("link-test-{}", std::process::id()));
        let path = dir.join("engine.sock");
        let server_path = path.clone();
        std::thread::spawn(move || serve(&server_path, |_| Host::demo()));
        let (tx_a, rx_a) = mpsc::channel();
        let (tx_b, rx_b) = mpsc::channel();
        let (mut a, engine_a) =
            Client::connect(&path, &["false".into()], tx_a, |u| u).expect("client A");
        let (_b, _) = Client::connect(&path, &["false".into()], tx_b, |u| u).expect("client B");

        let room = engine_a.rooms()[0].id.clone();
        let target = Target::Room(room.clone());
        a.send(Action::Engine(Command::SetDraft {
            target: target.clone(),
            text: "brouillon partagé".into(),
        }))
        .unwrap();
        let update = rx_b.recv_timeout(Duration::from_secs(2)).expect("B reçoit");
        assert_eq!(update.engine.draft(&target), "brouillon partagé");
        let mine = rx_a.recv_timeout(Duration::from_secs(2)).expect("A reçoit");
        assert_eq!(mine.ack, 1);

        let before = update.engine.room(&room).unwrap().main().len();
        a.send(Action::Engine(Command::Send {
            target: target.clone(),
            body: "bonjour".into(),
        }))
        .unwrap();
        let update = rx_b
            .recv_timeout(Duration::from_secs(2))
            .expect("B reçoit l'envoi");
        assert_eq!(update.engine.room(&room).unwrap().main().len(), before + 1);
        assert_eq!(update.engine.draft(&target), "");
        let _ = std::fs::remove_dir_all(dir);
    }
}
