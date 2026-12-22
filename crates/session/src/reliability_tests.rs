//! Pannes simulées sur un faux serveur Matrix local : coupure, refus, message
//! en double, longue absence, session refusée.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{Command, Engine, EventId, RoomId, Target, UserId};
use matrix_sdk::test_utils::mocks::MatrixMockServer;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, Request, Respond, ResponseTemplate};

use crate::{Apply, End, Order, serve};

const ROOM: &str = "!essai:exemple.org";
const PACE: Duration = Duration::from_millis(20);

/// Réponses données dans l'ordre ; la dernière règle sert ensuite sans fin.
struct Script {
    steps: Mutex<VecDeque<ResponseTemplate>>,
    then: ResponseTemplate,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Respond for Script {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        self.seen.lock().unwrap().push(request.url.path().into());
        self.steps
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| self.then.clone())
    }
}

type Seen = Arc<Mutex<Vec<String>>>;

async fn route(
    server: &MatrixMockServer,
    verb: &str,
    path: &str,
    steps: Vec<ResponseTemplate>,
    then: ResponseTemplate,
) -> Seen {
    let seen = Seen::default();
    Mock::given(method(verb))
        .and(path_regex(path))
        .respond_with(Script {
            steps: Mutex::new(steps.into()),
            then,
            seen: Arc::clone(&seen),
        })
        .mount(server.server())
        .await;
    seen
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

fn down() -> ResponseTemplate {
    ResponseTemplate::new(502).set_body_string("<html>panne</html>")
}

fn refused(code: u16, errcode: &str) -> ResponseTemplate {
    ResponseTemplate::new(code).set_body_json(json!({"errcode": errcode, "error": "non"}))
}

fn text(id: &str, sender: &str, body: &str, ts: u64) -> Value {
    json!({
        "type": "m.room.message", "event_id": id, "sender": sender,
        "origin_server_ts": ts * 1000,
        "content": {"msgtype": "m.text", "body": body},
    })
}

/// Synchronisation avec ces messages dans le salon d'essai.
fn sync(next: &str, limited: bool, events: Vec<Value>) -> ResponseTemplate {
    let member = json!({
        "type": "m.room.member", "event_id": "$membre", "sender": "@example:localhost",
        "state_key": "@example:localhost", "origin_server_ts": 1,
        "content": {"membership": "join"},
    });
    ok(json!({
        "next_batch": next,
        "rooms": {"join": {ROOM: {
            "state": {"events": [member]},
            "timeline": {"events": events, "limited": limited, "prev_batch": format!("avant-{next}")},
        }}},
    }))
}

/// Synchronisation sans nouveauté (attend un peu, comme un vrai serveur).
fn quiet() -> ResponseTemplate {
    ok(json!({"next_batch": "calme"})).set_delay(Duration::from_millis(30))
}

struct Session {
    engine: Arc<Mutex<Engine>>,
    orders: mpsc::UnboundedSender<Order>,
    end: tokio::task::JoinHandle<Result<(), End>>,
}

impl Session {
    async fn open(server: &MatrixMockServer) -> Self {
        let client = server.client_builder().build().await;
        let engine = Arc::new(Mutex::new(Engine::new(UserId(String::new()), "")));
        let shared = Arc::clone(&engine);
        let apply: Apply = Arc::new(move |change| change(&mut shared.lock().unwrap()));
        let (orders, outbox) = mpsc::unbounded_channel();
        let end = tokio::spawn(serve(
            client,
            apply,
            Arc::new(|_: &str, _: &str, _: &str| {}),
            outbox,
            PACE,
        ));
        Session {
            engine,
            orders,
            end,
        }
    }

    fn act(&self, command: Command) -> Option<EventId> {
        let local = self.engine.lock().unwrap().submit(&command).unwrap();
        self.orders.send((command, local.clone())).unwrap();
        local
    }

    fn bodies(&self) -> Vec<String> {
        let engine = self.engine.lock().unwrap();
        engine
            .room(&room())
            .map(|r| r.main().iter().map(|m| m.body.clone()).collect())
            .unwrap_or_default()
    }

    /// Attend que `ready` soit vrai (5 s au plus).
    async fn until(&self, what: &str, ready: impl Fn(&Engine) -> bool) {
        for _ in 0..250 {
            if ready(&self.engine.lock().unwrap()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let notice = self.engine.lock().unwrap().notice().to_owned();
        panic!("{what} : {:?}, avis « {notice} »", self.bodies());
    }
}

fn room() -> RoomId {
    RoomId(ROOM.into())
}

fn send(body: &str) -> Command {
    Command::Send {
        target: Target::Room(room()),
        body: body.into(),
    }
}

fn has(e: &Engine, body: &str) -> bool {
    e.room(&room())
        .is_some_and(|r| r.main().iter().any(|m| m.body == body))
}

/// Serveur avec le salon d'essai et un message, puis `steps` à la suite.
async fn server_with(steps: Vec<ResponseTemplate>) -> (MatrixMockServer, Seen) {
    let server = MatrixMockServer::new().await;
    let mut all = vec![sync(
        "s1",
        false,
        vec![text("$un", "@alice:exemple.org", "un", 100)],
    )];
    all.extend(steps);
    let seen = route(&server, "GET", "/sync$", all, quiet()).await;
    // Salon non chiffré.
    server.mock_room_state_encryption().plain().mount().await;
    (server, seen)
}

#[tokio::test]
async fn la_synchronisation_reprend_apres_une_coupure() {
    let (server, _) = server_with(vec![
        down(),
        down(),
        down(),
        sync(
            "s2",
            false,
            vec![text("$deux", "@alice:exemple.org", "deux", 200)],
        ),
    ])
    .await;
    let s = Session::open(&server).await;
    s.until("message d'après la coupure", |e| has(e, "deux"))
        .await;
    s.until("avis de coupure retiré", |e| e.notice().is_empty())
        .await;
    assert!(!s.end.is_finished());
}

#[tokio::test]
async fn demarrer_hors_ligne_puis_se_connecter() {
    let server = MatrixMockServer::new().await;
    let first = sync(
        "s1",
        false,
        vec![text("$un", "@alice:exemple.org", "un", 100)],
    );
    route(
        &server,
        "GET",
        "/sync$",
        vec![down(), down(), first],
        quiet(),
    )
    .await;
    let s = Session::open(&server).await;
    s.until("conversation chargée", |e| has(e, "un")).await;
}

#[tokio::test]
async fn session_refusee_mais_pas_pour_une_panne() {
    let (server, _) = server_with(vec![down(), refused(401, "M_UNKNOWN_TOKEN")]).await;
    let s = Session::open(&server).await;
    let end = tokio::time::timeout(Duration::from_secs(10), s.end)
        .await
        .expect("fin de session")
        .unwrap();
    assert!(matches!(end, Err(End::Rejected)));
}

#[tokio::test]
async fn un_envoi_coupe_repart_sans_doublon() {
    let (server, _) = server_with(vec![]).await;
    let puts = route(
        &server,
        "PUT",
        "/send/m.room.message/",
        vec![down(), down()],
        ok(json!({"event_id": "$envoye"})),
    )
    .await;
    let s = Session::open(&server).await;
    s.until("salon", |e| has(e, "un")).await;
    let local = s.act(send("bonjour")).unwrap();
    s.until("envoi confirmé", |e| {
        e.room(&room())
            .unwrap()
            .find(&EventId("$envoye".into()))
            .is_some_and(|m| !m.pending && !m.failed)
    })
    .await;
    assert!(
        s.engine
            .lock()
            .unwrap()
            .room(&room())
            .unwrap()
            .find(&local)
            .is_none()
    );
    let puts = puts.lock().unwrap();
    assert_eq!(puts.len(), 3);
    assert!(
        puts.iter().all(|p| *p == puts[0]),
        "même numéro de transaction"
    );
}

#[tokio::test]
async fn un_refus_se_voit_puis_se_renvoie_ou_s_abandonne() {
    let (server, _) = server_with(vec![]).await;
    let no = || refused(403, "M_FORBIDDEN");
    route(
        &server,
        "PUT",
        "/send/m.room.message/",
        vec![no(), no(), no()],
        ok(json!({"event_id": "$enfin"})),
    )
    .await;
    let s = Session::open(&server).await;
    s.until("salon", |e| has(e, "un")).await;
    let failed = |id: EventId| {
        move |e: &Engine| {
            e.room(&room())
                .unwrap()
                .find(&id)
                .is_some_and(|m| m.failed && !m.pending)
        }
    };
    let first = s.act(send("abandonné")).unwrap();
    s.until("premier refus", failed(first.clone())).await;
    s.act(Command::Discard {
        room: room(),
        message: first,
    });
    assert_eq!(s.bodies(), ["un"]);

    let second = s.act(send("important")).unwrap();
    s.until("deuxième refus", failed(second.clone())).await;
    let again = Command::Resend {
        room: room(),
        message: second.clone(),
    };
    s.act(again.clone());
    s.until("troisième refus", failed(second)).await;
    s.act(again);
    s.until("renvoi accepté", |e| {
        e.room(&room())
            .unwrap()
            .find(&EventId("$enfin".into()))
            .is_some_and(|m| m.body == "important" && !m.failed)
    })
    .await;
    assert_eq!(s.bodies(), ["un", "important"]);
}

#[tokio::test]
async fn les_messages_manques_reviennent_a_leur_place() {
    // Après une absence, le serveur n'envoie que le dernier message (« cinq »).
    let (server, _) = server_with(vec![sync(
        "s2",
        true,
        vec![text("$cinq", "@alice:exemple.org", "cinq", 500)],
    )])
    .await;
    let page = |ids: &[(&str, &str, u64)], end: Option<&str>| {
        let chunk: Vec<Value> = ids
            .iter()
            .map(|(id, body, ts)| {
                let mut e = text(id, "@alice:exemple.org", body, *ts);
                e["room_id"] = json!(ROOM);
                e
            })
            .collect();
        let mut v = json!({"start": "x", "chunk": chunk});
        if let Some(end) = end {
            v["end"] = json!(end);
        }
        v
    };
    // Le salon tient en peu de messages : la page dépend du jeton demandé.
    struct Pages(Value, Value, Value);
    impl Respond for Pages {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let from = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "from")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            ok(match from.as_str() {
                "avant-s2" => self.0.clone(),
                "suite" => self.1.clone(),
                _ => self.2.clone(),
            })
        }
    }
    Mock::given(method("GET"))
        .and(path_regex("/messages$"))
        .respond_with(Pages(
            page(
                &[("$quatre", "quatre", 400), ("$trois", "trois", 300)],
                Some("suite"),
            ),
            page(&[("$deux", "deux", 200), ("$un", "un", 100)], Some("debut")),
            page(&[], None),
        ))
        .mount(server.server())
        .await;
    let s = Session::open(&server).await;
    s.until("trou comblé", |e| has(e, "deux") && has(e, "cinq"))
        .await;
    assert_eq!(s.bodies(), ["un", "deux", "trois", "quatre", "cinq"]);
}

#[tokio::test]
async fn sujet_refuse_puis_droits_changes() {
    // Je suis administrateur de ce salon (niveau 100), Alice simple membre.
    let mut first = json!({"next_batch": "s1", "rooms": {"join": {}}});
    let state = |kind: &str, key: &str, content: Value| {
        json!({
            "type": kind, "event_id": format!("$etat-{kind}-{}", key.len()),
            "sender": "@example:localhost", "state_key": key,
            "origin_server_ts": 1, "content": content,
        })
    };
    first["rooms"]["join"][ROOM] = json!({
        "state": {"events": [
            state("m.room.create", "", json!({"room_version": "10", "creator": "@example:localhost"})),
            state("m.room.member", "@example:localhost", json!({"membership": "join"})),
            state("m.room.member", "@alice:exemple.org", json!({"membership": "join"})),
            state("m.room.topic", "", json!({"topic": "ancien"})),
            state("m.room.power_levels", "", json!({"users": {"@example:localhost": 100}})),
        ]},
        "timeline": {"events": [text("$un", "@alice:exemple.org", "un", 100)], "limited": false},
    });
    let server = MatrixMockServer::new().await;
    route(&server, "GET", "/sync$", vec![ok(first)], quiet()).await;
    route(
        &server,
        "PUT",
        "/state/m.room.topic",
        vec![],
        refused(403, "M_FORBIDDEN"),
    )
    .await;
    let bodies: Arc<Mutex<Vec<Value>>> = Default::default();
    let kept = Arc::clone(&bodies);
    Mock::given(method("PUT"))
        .and(path_regex("/state/m.room.power_levels"))
        .respond_with(move |r: &Request| {
            kept.lock().unwrap().push(r.body_json().unwrap());
            ok(json!({"event_id": "$droits"}))
        })
        .mount(server.server())
        .await;
    let s = Session::open(&server).await;
    let me = UserId("@example:localhost".into());
    let alice = UserId("@alice:exemple.org".into());
    s.until("droits connus", |e| {
        e.room(&room())
            .is_some_and(|r| r.can_topic && r.may_set_level(&me, &alice, 50))
    })
    .await;
    // Les membres sont connus dès la première apparition du salon.
    assert_eq!(
        s.engine
            .lock()
            .unwrap()
            .room(&room())
            .unwrap()
            .members
            .len(),
        2
    );
    s.act(Command::SetTopic {
        room: room(),
        topic: "nouveau".into(),
    });
    s.until("ancien sujet rétabli", |e| {
        e.notice().contains("Sujet non changé") && e.room(&room()).unwrap().topic == "ancien"
    })
    .await;
    s.act(Command::SetLevel {
        room: room(),
        user: alice.clone(),
        level: 50,
    });
    s.until("droits envoyés", |_| !bodies.lock().unwrap().is_empty())
        .await;
    let sent = bodies.lock().unwrap()[0].clone();
    assert_eq!(sent["users"]["@alice:exemple.org"], 50);
    assert_eq!(sent["users"]["@example:localhost"], 100);
}

#[tokio::test]
async fn l_original_d_un_gif_est_telecharge_a_la_demande() {
    let gif = |id: &str, size: u64| {
        json!({
            "type": "m.room.message", "event_id": id, "sender": "@alice:exemple.org",
            "origin_server_ts": 100,
            "content": {"msgtype": "m.image", "body": "chat", "url": "mxc://localhost/chat",
                "info": {"mimetype": "image/gif", "size": size}},
        })
    };
    let mut first = json!({"next_batch": "s1", "rooms": {"join": {}}});
    first["rooms"]["join"][ROOM] = json!({
        "timeline": {"events": [gif("$essai-gif", 9), gif("$essai-lourd", 90_000_000)], "limited": false},
    });
    let server = MatrixMockServer::new().await;
    route(&server, "GET", "/sync$", vec![ok(first)], quiet()).await;
    let bytes = ResponseTemplate::new(200).set_body_raw(b"GIF89a...".to_vec(), "image/gif");
    route(&server, "GET", "/download/localhost/chat", vec![], bytes).await;
    let s = Session::open(&server).await;
    let find = |e: &Engine, id: &str| {
        let message = e.room(&room())?.find(&EventId(id.into()))?;
        message.attachment.clone()
    };
    s.until("GIF reçus", |e| {
        find(e, "$essai-gif").is_some_and(|a| a.animated && a.animation.is_none())
            && find(e, "$essai-lourd").is_some()
    })
    .await;
    let animate = |id: &str| Command::Animate {
        room: room(),
        message: EventId(id.into()),
    };
    s.act(animate("$essai-lourd"));
    s.until("trop lourd", |e| e.notice().contains("trop lourd"))
        .await;
    s.act(animate("$essai-gif"));
    s.until("original téléchargé", |e| {
        find(e, "$essai-gif").is_some_and(|a| a.animation.is_some())
    })
    .await;
    let path = find(&s.engine.lock().unwrap(), "$essai-gif")
        .unwrap()
        .animation
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"GIF89a...");
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn qui_ecrit_s_affiche_puis_s_efface() {
    let alice = "@alice:exemple.org";
    let typing = |next: &str, events: Vec<Value>, users: Value| {
        let mut body = json!({"next_batch": next, "rooms": {"join": {}}});
        body["rooms"]["join"][ROOM] = json!({
            "timeline": {"events": events, "limited": false},
            "ephemeral": {"events": [{"type": "m.typing", "content": {"user_ids": users}}]},
        });
        ok(body).set_delay(Duration::from_millis(150))
    };
    let server = MatrixMockServer::new().await;
    let all = vec![
        sync("s1", false, vec![text("$un", alice, "un", 100)]),
        sync("s2", false, vec![]),
        // Moi aussi, depuis un autre client : je ne me vois pas écrire.
        typing("s3", vec![], json!([alice, "@example:localhost"])),
        typing("s4", vec![text("$deux", alice, "deux", 200)], json!([])),
        typing("s5", vec![], json!([alice])),
        // Coupure : on ne sait plus qui écrit.
        ResponseTemplate::new(502).set_delay(Duration::from_millis(150)),
    ];
    route(&server, "GET", "/sync$", all, quiet()).await;
    let s = Session::open(&server).await;
    let who = |e: &Engine| e.room(&room()).map(|r| r.typing.clone());
    let writing = Some(vec![UserId(alice.into())]);
    s.until("Alice écrit", |e| who(e) == writing).await;
    s.until("message reçu, elle n'écrit plus", |e| {
        e.room(&room()).unwrap().main().len() == 2 && who(e) == Some(vec![])
    })
    .await;
    s.until("Alice écrit de nouveau", |e| who(e) == writing)
        .await;
    s.until("effacé par la coupure", |e| who(e) == Some(vec![]))
        .await;
}

#[tokio::test]
async fn je_signale_que_j_ecris_puis_que_j_ai_fini() {
    let server = MatrixMockServer::new().await;
    let first = vec![sync(
        "s1",
        false,
        vec![text("$un", "@alice:exemple.org", "un", 100)],
    )];
    route(&server, "GET", "/sync$", first, quiet()).await;
    let told: Arc<Mutex<Vec<bool>>> = Default::default();
    let kept = Arc::clone(&told);
    Mock::given(method("PUT"))
        .and(path_regex("/typing/@example:localhost$|/typing/%40example"))
        .respond_with(move |r: &Request| {
            let body: Value = r.body_json().unwrap();
            kept.lock().unwrap().push(body["typing"] == true);
            ok(json!({}))
        })
        .mount(server.server())
        .await;
    let s = Session::open(&server).await;
    s.until("salon chargé", |e| {
        e.room(&room()).is_some() && !e.loading()
    })
    .await;
    let draft = |text: &str| Command::SetDraft {
        target: Target::Room(room()),
        text: text.into(),
    };
    s.act(draft("b"));
    s.until("signalé", |_| *told.lock().unwrap() == [true])
        .await;
    // Les frappes suivantes ne sollicitent pas le serveur.
    s.act(draft("bo"));
    s.act(draft("bon"));
    // Champ vidé : terminé.
    s.act(draft(""));
    s.until("terminé", |_| *told.lock().unwrap() == [true, false])
        .await;
    // Envoi : terminé aussi, sans attendre les 4 s.
    s.act(draft("bonjour"));
    s.until("signalé de nouveau", |_| told.lock().unwrap().len() == 3)
        .await;
    s.act(Command::Send {
        target: Target::Room(room()),
        body: "bonjour".into(),
    });
    s.until("terminé par l'envoi", |_| {
        *told.lock().unwrap() == [true, false, true, false]
    })
    .await;
}
