//! Maquette du jalon 1 : interface terminal sur un moteur fictif (deux salons,
//! sans serveur ni compte).
//!
//! Usage : `tui [--open <adresse>]`, par exemple `--open 'room/!salon-a:fictif'`.

mod app;
mod avatars;
mod cards;
mod clipboard;
mod dates;
mod format;
mod gif;
mod notify;
mod splash;
mod theme;
mod ui;
mod wizard;

use std::io::stdout;
use std::sync::mpsc;

use engine::Target;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::crossterm::event::{
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::supports_keyboard_enhancement;
use ratatui_image::picker::Picker;
use ratatui_image::picker::cap_parser::QueryStdioOptions;

use app::{App, Backend, Focus};

/// Ce qui réveille la boucle : une touche ou la souris, ou un nouvel état du moteur.
enum Wake {
    Term(Event),
    Engine(link::Incoming),
    /// Réponse du modèle embarqué (Relire / Réécrire).
    Assist(Result<String, String>),
    /// Image suivante du GIF sélectionné.
    Gif(gif::Frame),
}

/// Demande à macOS de lancer le moteur résident (scripts/install.sh). Faux s'il
/// n'est pas installé, ou si ce programme n'est pas la version installée.
fn start_resident() -> bool {
    let installed =
        std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/bin/matruix"));
    if std::env::var_os("MX_ENGINE_SOCKET").is_some() || std::env::current_exe().ok() != installed {
        return false;
    }
    // SAFETY : simple lecture de l'identifiant de l'utilisateur.
    let uid = unsafe { libc::getuid() };
    std::process::Command::new("/bin/launchctl")
        .args([
            "kickstart",
            &format!("gui/{uid}/io.github.cookigram.matruix.engine"),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Jeton de reprise de Rex : le garder pour soi, ne pas le transmettre aux
    // processus lancés ensuite (moteur, onglets), comme le demande le protocole.
    let resume_token = std::env::var(rex_adapter::resume::TOKEN_VAR).ok();
    // SAFETY : aucun autre fil n'existe encore à ce stade du démarrage.
    unsafe { std::env::remove_var(rex_adapter::resume::TOKEN_VAR) };

    let args: Vec<String> = std::env::args().skip(1).collect();
    // Chemin de la socket du mode réel (script d'installation, launchd).
    if args.first().map(String::as_str) == Some("--live-socket") {
        println!("{}", link::live_socket_path().display());
        return Ok(());
    }
    // Clic sur une alerte : ouvrir la cible dans un onglet Rex et l'afficher.
    if args.first().map(String::as_str) == Some("--rex-open") {
        return rex_open(args.get(1).map(String::as_str).unwrap_or_default());
    }
    if args.first().map(String::as_str) == Some("--engine-server") {
        // Processus du moteur partagé, lancé par la première fenêtre : relié au
        // serveur Matrix si un compte est connecté, sinon la maquette fictive.
        let path = args
            .get(1)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(link::socket_path);
        // Le compte n'est servi que sur la socket du mode réel : la maquette
        // (--demo compris) reste fictive même si un compte est connecté.
        let live_socket = path.file_name().is_some_and(|n| n == "live.sock");
        let account = config::path()
            .ok()
            .and_then(|p| config::load(&p).ok().flatten())
            .filter(|c| live_socket && c.account.is_some());
        // Moteur résident (launchd) : seulement pour un compte connecté.
        let resident = args.iter().any(|a| a == "--resident");
        if resident && account.is_none() {
            return Ok(());
        }
        // Lancé par une fenêtre alors que le moteur de l'ouverture de session
        // est installé : c'est à lui de démarrer (il reste actif sans fenêtre).
        if !resident && account.is_some() && start_resident() {
            return Ok(());
        }
        link::serve_with(&path, resident, move |feed| match account {
            Some(config) => {
                let user = config
                    .account
                    .as_ref()
                    .map(|a| a.user.clone())
                    .unwrap_or_default();
                let apply: session::Apply =
                    std::sync::Arc::new(move |change| feed.update(move |e| change(e)));
                let outbox = session::start(config, apply, std::sync::Arc::new(notify::show));
                link::Host::live(
                    engine::Engine::new(engine::UserId(user.clone()), &user),
                    Box::new(outbox),
                )
            }
            None => link::Host::demo(),
        })?;
        return Ok(());
    }
    // --demo : la maquette fictive, sans assistant ni compte (démonstrations).
    let demo = args.iter().any(|a| a == "--demo");
    let open = parse_args(args.into_iter().filter(|a| a != "--demo"))?;

    let mut terminal = ratatui::init();
    // En cas de plantage, rendre un terminal propre (souris, clavier, écran)
    // avant d'afficher le message, sinon le shell se remplit d'événements souris.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(
            stdout(),
            DisableMouseCapture,
            DisableFocusChange,
            PopKeyboardEnhancementFlags
        );
        ratatui::restore();
        previous(info);
    }));
    // Détecte le protocole d'image du terminal (kitty dans Rex), sinon demi-blocs.
    // Images kitty compressées (o=z) si le terminal le gère : le grand logo de
    // l'ouverture (aplats de couleur) passe beaucoup plus vite. (La mémoire
    // partagée, essayée, n'est pas gérée par Rex.)
    let options = QueryStdioOptions {
        kitty_compression: true,
        ..QueryStdioOptions::default()
    };
    let picker =
        Picker::from_query_stdio_with_options(options).unwrap_or_else(|_| Picker::halfblocks());
    // Première connexion : sans fichier de configuration, la fenêtre principale
    // lance l'assistant, qui l'écrit. Fichier présent : pas d'assistant.
    let mut setup_note = None;
    let config_path = config::path()?;
    let mut settings = match config::load(&config_path) {
        Ok(found) => found,
        Err(e) => {
            setup_note = Some(format!("Configuration illisible : {e}"));
            None
        }
    };
    // Couleurs choisies, dès l'assistant et l'écran d'ouverture.
    if let Some(config) = &settings {
        theme::select(&config.display.theme);
    }
    if demo {
        settings = settings.map(|mut c| {
            c.account = None;
            c
        });
    }
    if open.is_none() && setup_note.is_none() && !demo {
        // Pas de fichier : assistant ; pas encore de compte : connexion SSO.
        if settings.is_none() {
            match wizard::run(&mut terminal, &config_path)? {
                wizard::Outcome::Saved(config) => settings = Some(config),
                wizard::Outcome::Quit => {
                    ratatui::restore();
                    return Ok(());
                }
            }
        }
        if let Some(config) = settings.clone().filter(|c| c.account.is_none()) {
            match wizard::login(&mut terminal, &config_path, config)? {
                wizard::Outcome::Saved(config) => {
                    setup_note = config
                        .account
                        .as_ref()
                        .map(|a| format!("Connecté : {}", a.user));
                    settings = Some(config);
                }
                wizard::Outcome::Quit => {
                    ratatui::restore();
                    return Ok(());
                }
            }
        }
    }
    // Compte connecté : moteur relié au serveur (socket à part de la maquette).
    let live = settings.as_ref().is_some_and(|c| c.account.is_some());
    let socket = if live {
        link::live_socket_path()
    } else {
        link::socket_path()
    };

    // Écran d'ouverture (fenêtre principale seulement) : le cochon s'affiche tout
    // de suite, le chargement se fait derrière, puis la pluie révèle l'interface.
    let splash = if open.is_none() {
        splash::Splash::show(&mut terminal, &picker)?
    } else {
        None
    };

    // Moteur partagé : s'y connecter, en le démarrant au besoin.
    let (wake_tx, wake_rx) = mpsc::channel::<Wake>();
    let start = vec![
        std::env::current_exe()?.to_string_lossy().into_owned(),
        "--engine-server".to_owned(),
        socket.to_string_lossy().into_owned(),
    ];
    let connected = link::Client::connect(&socket, &start, wake_tx.clone(), Wake::Engine);
    let (engine, backend, warning) = match connected {
        Ok((client, engine)) => (engine, Backend::Shared(client), None),
        Err(e) => {
            let host = link::Host::demo();
            let warning =
                format!("Moteur partagé indisponible ({e}) : état propre à cette fenêtre.");
            (
                host.engine.clone(),
                Backend::Local(Box::new(host)),
                Some(warning),
            )
        }
    };

    let title = open.clone();
    let mut app = App::new(engine, backend, open, avatars::Avatars::load(&picker));
    // Relire / Réécrire : traitement sur ce Mac, dans un fil à part.
    let assist_tx = wake_tx.clone();
    app.assist_spawn = Some(Box::new(move |kind, draft| {
        let tx = assist_tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Wake::Assist(polish::run(kind, &draft)));
        });
    }));
    let gif_tx = wake_tx.clone();
    app.gif_sink = Some(std::sync::Arc::new(move |frame| {
        gif_tx.send(Wake::Gif(frame)).is_ok()
    }));
    app.live = live;
    if let Some(config) = &settings {
        app.room_order = config.display.room_order;
        app.call = config.call.clone();
        app.style = app::TimelineStyle::from_id(&config.display.style);
        app.config_path = Some(config_path.clone());
        app.sync_rooms();
        if app.pinned.is_none() && !app.rooms.is_empty() {
            app.select_room(0);
        }
    }
    if let Some(warning) = warning {
        app.status = warning;
    }
    if let Some(note) = setup_note {
        app.status = note;
    }
    // Questions au terminal avant de lancer le fil qui lit les touches : ce fil
    // garderait la lecture et la question attendrait sa limite (2 s, écran figé).
    execute!(stdout(), EnableMouseCapture, EnableFocusChange)?;
    // Protocole clavier de kitty (géré par Rex) : distingue Ctrl+O de Ctrl+Maj+O.
    let enhanced = matches!(supports_keyboard_enhancement(), Ok(true));
    if enhanced {
        let _ = execute!(
            stdout(),
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        );
    }
    if let Some(splash) = splash {
        splash.rain(&mut terminal, &mut app)?;
    }
    // Touches et souris lues dans un fil à part, après la détection d'image.
    std::thread::spawn(move || {
        while let Ok(event) = event::read() {
            if wake_tx.send(Wake::Term(event)).is_err() {
                break;
            }
        }
    });
    // Titre de l'onglet (sauvegardé puis restauré) et couleur de fond par défaut
    // du terminal, pour que la marge de la fenêtre Rex prenne la couleur de l'appli.
    // Commande qui relance cette fenêtre sur la même cible après un redémarrage de Rex.
    if let Some(token) = &resume_token {
        let mut argv = vec![std::env::current_exe()?.to_string_lossy().into_owned()];
        if let Some(target) = &title {
            argv.extend(["--open".to_owned(), target.to_address()]);
        }
        let cwd = std::env::current_dir()
            .ok()
            .map(|d| d.to_string_lossy().into_owned());
        emit(&rex_adapter::resume::report(
            token,
            std::process::id(),
            unix_time(),
            &argv,
            cwd.as_deref(),
        ));
    }
    let title = ui::window_title(&app, title.as_ref());
    set_window_look(&title);
    // Fenêtre principale : noter son bloc Rex pour que les onglets y reviennent (m).
    let main_block = if app.pinned.is_none() {
        std::env::var("REX_BLOCK").ok().filter(|b| !b.is_empty())
    } else {
        None
    };
    if let Some(block) = &main_block {
        let _ = std::fs::write(link::main_block_file(), block);
    }
    let result = run(&mut terminal, &mut app, &wake_rx);
    if let Some(block) = &main_block
        && std::fs::read_to_string(link::main_block_file())
            .ok()
            .as_deref()
            == Some(block)
    {
        let _ = std::fs::remove_file(link::main_block_file());
    }
    emit(&rex_adapter::status::clear());
    // Sortie voulue (q, Ctrl+C) : Rex ne doit pas relancer cette fenêtre.
    if app.quit
        && let Some(token) = &resume_token
    {
        emit(&rex_adapter::resume::clear(
            token,
            std::process::id(),
            unix_time(),
        ));
    }
    restore_window_look();
    if enhanced {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
    let _ = execute!(stdout(), DisableMouseCapture, DisableFocusChange);
    ratatui::restore();
    result.map_err(Into::into)
}

fn emit(sequence: &str) {
    use std::io::Write;
    let mut out = stdout();
    let _ = out.write_all(sequence.as_bytes());
    let _ = out.flush();
}

fn unix_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// XTWINOPS 22 sauvegarde le titre, OSC 2 le change, OSC 11 change le fond par défaut.
fn set_window_look(title: &str) {
    use std::io::Write;
    let (r, g, b) = match ui::theme::app_bg() {
        ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    };
    let mut out = stdout();
    let _ = write!(
        out,
        "\x1b[22;0t\x1b]2;{title}\x1b\\\x1b]11;rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\"
    );
    let _ = out.flush();
}

/// OSC 111 rend le fond d'origine, XTWINOPS 23 le titre d'origine.
fn restore_window_look() {
    use std::io::Write;
    let mut out = stdout();
    let _ = write!(out, "\x1b]111\x1b\\\x1b[23;0t");
    let _ = out.flush();
}

/// Ouvre une adresse (`room/…` ou `room/…/thread/…`) dans un onglet Rex
/// dédié, comme `o`, puis met l'application Rex au premier plan. Appelé par
/// l'application d'alertes quand on clique une alerte.
fn rex_open(address: &str) -> Result<(), Box<dyn std::error::Error>> {
    let target = engine::Target::parse(address).map_err(|e| format!("adresse invalide : {e:?}"))?;
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let command = [exe, "--open".to_owned(), target.to_address()];
    rex_adapter::open(&target, &command, true)?;
    let _ = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Rex"])
        .status();
    Ok(())
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Option<Target>, String> {
    let mut open = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--open" => {
                let address = args.next().ok_or("--open attend une adresse")?;
                open = Some(Target::parse(&address).map_err(|e| e.to_string())?);
            }
            "-h" | "--help" => {
                println!(
                    "Usage : tui [--open <adresse>]\n  adresse : room/<id> ou room/<id>/thread/<id>"
                );
                std::process::exit(0);
            }
            other => return Err(format!("argument inconnu : {other}")),
        }
    }
    Ok(open)
}

/// Boucle sans minuterie : on ne redessine qu'après un événement.
fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    wake: &mpsc::Receiver<Wake>,
) -> std::io::Result<()> {
    // Dernier état signalé à Rex : on ne le renvoie que s'il change.
    let mut reported = None;
    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;
        let status = app.rex_status();
        if reported.as_ref() != Some(&status) {
            let (state, title, msg) = &status;
            emit(&rex_adapter::status::report(*state, title, msg.as_deref()));
            reported = Some(status);
        }
        // Ce qui vient d'être affiché devient lu ; redessiner pour mettre à jour les compteurs.
        if app.mark_visible() {
            continue;
        }
        app.request_older();
        if app.animate() {
            continue;
        }
        if app.quit {
            return Ok(());
        }
        let event = match wake.recv() {
            Ok(Wake::Term(event)) => event,
            Ok(Wake::Engine(incoming)) => {
                app.incoming(incoming);
                continue;
            }
            Ok(Wake::Assist(result)) => {
                app.assist_done(result);
                continue;
            }
            Ok(Wake::Gif(frame)) => {
                app.gif_frame(frame);
                continue;
            }
            Err(_) => return Ok(()),
        };
        match event {
            Event::FocusGained => app.active = true,
            Event::FocusLost => app.active = false,
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                app.status.clear();
                handle_key(app, key);
            }
            // Menu ouvert : il reçoit la souris (survol, clic) ; un clic ailleurs le ferme.
            Event::Mouse(mouse) if app.menu.is_some() => {
                let screen = app.geometry.screen;
                let item = app
                    .menu
                    .as_ref()
                    .and_then(|m| m.item_at(screen, mouse.column, mouse.row));
                match mouse.kind {
                    MouseEventKind::Moved => {
                        if let (Some(menu), Some(item)) = (&mut app.menu, item) {
                            menu.pick = item;
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left) => match item {
                        Some(item) => app.menu_run(Some(item)),
                        None => app.menu = None,
                    },
                    MouseEventKind::Down(MouseButton::Right) if item.is_none() => {
                        app.right_click(mouse.column, mouse.row);
                    }
                    MouseEventKind::Down(_)
                    | MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown => {
                        app.menu = None;
                    }
                    _ => {}
                }
            }
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    app.status.clear();
                    app.click(mouse.column, mouse.row);
                }
                MouseEventKind::Down(MouseButton::Right) => {
                    app.status.clear();
                    app.right_click(mouse.column, mouse.row);
                }
                MouseEventKind::ScrollDown => app.wheel(mouse.column, mouse.row, 3),
                MouseEventKind::ScrollUp => app.wheel(mouse.column, mouse.row, -3),
                _ => {}
            },
            _ => {}
        }
    }
}

fn handle_key(app: &mut App, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.quit = true;
        return;
    }
    // Proposition de Relire / Réécrire : Entrée l'applique, Échap la refuse.
    if matches!(app.assist, Some(app::Assist::Proposal { .. })) {
        match key.code {
            KeyCode::Enter => app.assist_apply(),
            KeyCode::Esc => app.assist_cancel(),
            _ => {}
        }
        return;
    }
    if app.composer.is_some() {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('r') if ctrl => app.start_assist(polish::Kind::Proofread),
            KeyCode::Char('e') if ctrl => app.start_assist(polish::Kind::Rewrite),
            KeyCode::Esc if app.assist.is_some() => app.assist_cancel(),
            KeyCode::Enter => app.composer_send(),
            KeyCode::Esc => app.composer_close(),
            KeyCode::Backspace => app.composer_edit(|text| {
                text.pop();
            }),
            // Comme dans un terminal (et l'insertion de vim) : Ctrl+W efface
            // le mot précédent, Ctrl+U la ligne.
            KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.composer_edit(delete_word);
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.composer_edit(String::clear);
            }
            // Les autres touches avec Ctrl ne s'écrivent pas dans le message.
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.composer_edit(|text| text.push(c));
            }
            _ => {}
        }
        return;
    }
    if matches!(
        app.dialog,
        Some(app::Dialog::Risky { .. } | app::Dialog::Level { .. })
    ) {
        match key.code {
            KeyCode::Enter => app.dialog_submit(),
            KeyCode::Char('o') => app.open_risky(),
            KeyCode::Esc => app.dialog = None,
            _ => {}
        }
        return;
    }
    if let Some(dialog) = &mut app.dialog {
        let text = match dialog {
            app::Dialog::Risky { .. } | app::Dialog::Level { .. } => return,
            app::Dialog::Topic { text } => text,
            app::Dialog::Edit { text, .. } => text,
            app::Dialog::Delete { reason, .. } => reason,
            app::Dialog::Attach { text, .. } => text,
        };
        match key.code {
            KeyCode::Enter => app.dialog_submit(),
            KeyCode::Esc => app.dialog = None,
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => text.push(c),
            _ => {}
        }
        return;
    }
    if app.reacting {
        match key.code {
            // Chiffre seul : réaction rapide ; sinon un emoji tapé ou collé.
            KeyCode::Char(c @ '1'..='8') if app.reaction_text.is_empty() => {
                let index = usize::from(c as u8 - b'1');
                app.react_with(ui::QUICK_REACTIONS[index]);
            }
            KeyCode::Enter => {
                let text = app.reaction_text.trim().to_owned();
                if text.is_empty() {
                    app.reacting = false;
                } else {
                    app.react_with(&text);
                }
            }
            KeyCode::Backspace => {
                app.reaction_text.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.reaction_text.push(c);
            }
            _ => app.reacting = false,
        }
        return;
    }
    if let Some(links) = app.links.clone() {
        match key.code {
            KeyCode::Char(c @ '1'..='9') => {
                if let Some(url) = links.get(usize::from(c as u8 - b'1')) {
                    app.open_url(url);
                }
            }
            _ => app.links = None,
        }
        return;
    }
    if let Some(verify) = app.engine.verify().cloned() {
        use engine::{Command, Verify};
        let command = match (verify, key.code) {
            (Verify::Compare(_), KeyCode::Char('o' | 'O' | 'y' | 'Y')) => {
                Some(Command::VerifyAnswer { matches: true })
            }
            (Verify::Compare(_), KeyCode::Char('n' | 'N')) => {
                Some(Command::VerifyAnswer { matches: false })
            }
            (Verify::Done | Verify::Cancelled(_), _) | (_, KeyCode::Esc) => {
                Some(Command::VerifyCancel)
            }
            _ => None,
        };
        if let Some(command) = command {
            app.command(command);
        }
        return;
    }
    if let Some(text) = &mut app.recovery {
        match key.code {
            KeyCode::Tab => {
                app.recovery = None;
                app.command(engine::Command::VerifyStart);
            }
            KeyCode::Enter => app.recovery_submit(),
            KeyCode::Esc => app.recovery = None,
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => text.push(c),
            _ => {}
        }
        return;
    }
    if app.menu.is_some() {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => app.menu_move(-1),
            KeyCode::Down | KeyCode::Char('j') => app.menu_move(1),
            KeyCode::Enter => app.menu_run(None),
            _ => app.menu = None,
        }
        return;
    }
    if app.members.is_some() {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => app.members_move(-1),
            KeyCode::Down | KeyCode::Char('j') => app.members_move(1),
            KeyCode::Enter => app.members_open(),
            KeyCode::Char('a') => app.members_level(100),
            KeyCode::Char('m') => app.members_level(50),
            KeyCode::Char('s') => app.members_level(0),
            _ => app.members = None,
        }
        return;
    }
    if app.find.is_some() {
        match key.code {
            KeyCode::Enter | KeyCode::Esc => app.find = None,
            KeyCode::Up => app.find_move(1),
            KeyCode::Down => app.find_move(-1),
            KeyCode::Backspace => app.find_edit(|text| {
                text.pop();
            }),
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.find_edit(|text| text.push(c));
            }
            _ => {}
        }
        return;
    }
    if app.search.is_some() {
        match key.code {
            KeyCode::Enter => app.search_open(),
            KeyCode::Esc => app.search_close(),
            KeyCode::Up => app.search_move(-1),
            KeyCode::Down => app.search_move(1),
            KeyCode::Backspace => app.search_edit(|text| {
                text.pop();
            }),
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.search_edit(|text| text.push(c));
            }
            _ => {}
        }
        return;
    }
    if app.help {
        app.help = false;
        return;
    }
    // Suites à deux touches (vim) : gg, za, zo, zc.
    if let Some(first) = app.pending.take() {
        match (first, key.code) {
            ('g', KeyCode::Char('g')) => match app.focus {
                Focus::Rooms => app.move_room(-(app.rooms.len() as isize)),
                Focus::Timeline => app.select_edge(false),
            },
            ('z', KeyCode::Char('a')) => app.toggle_thread(),
            ('z', KeyCode::Char('o')) => app.set_thread_open(true),
            ('z', KeyCode::Char('c')) => app.set_thread_open(false),
            ('z', KeyCode::Char('R')) => app.set_all_threads_open(true),
            ('z', KeyCode::Char('M')) => app.set_all_threads_open(false),
            _ => {}
        }
        return;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let half = (app.geometry.timeline_inner.height / 2).max(1) as isize;
    match key.code {
        KeyCode::Char('?') => app.help = true,
        KeyCode::Char('g' | 'z') if !ctrl => {
            if let KeyCode::Char(c) = key.code {
                app.pending = Some(c);
            }
        }
        // Défilement à la vim, dans la conversation.
        KeyCode::Char('d') if ctrl => app.scroll_by(half),
        KeyCode::Char('u') if ctrl => app.scroll_by(-half),
        KeyCode::Char('f') if ctrl => app.scroll_by(2 * half),
        KeyCode::Char('b') if ctrl => app.scroll_by(-2 * half),
        KeyCode::Char('q') => app.quit = true,
        // Dans la conversation (ou un onglet) : chercher dans les messages ;
        // dans la liste : chercher une conversation.
        KeyCode::Char('/') if app.focus == Focus::Timeline || app.pinned.is_some() => {
            app.start_find();
        }
        KeyCode::Char('/') => app.start_search(),
        KeyCode::Char('V') if app.live => app.start_recovery(),
        KeyCode::Char('T') => app.next_theme(),
        KeyCode::Char('S') => app.next_style(),
        KeyCode::Char('w') if !ctrl => app.start_members(),
        KeyCode::Char('M') if app.live || app.pinned.is_none() => app.toggle_mute(),
        KeyCode::Char('t') if !ctrl => app.start_topic(),
        KeyCode::Char('C') => app.join_call(),
        KeyCode::Tab => app.toggle_focus(),
        KeyCode::F(5) if !app.live => app.demo_late_reply(),
        KeyCode::F(6) if !app.live => app.demo_new_message(),
        KeyCode::Char('m') if app.pinned.is_some() => app.back_to_main(),
        // o / O : salon / fil dans un onglet Rex, en y basculant ;
        // Ctrl+O / Ctrl+Maj+O : même chose, sans quitter la fenêtre actuelle.
        KeyCode::Char('o' | 'O') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            let thread =
                key.modifiers.contains(KeyModifiers::SHIFT) || key.code == KeyCode::Char('O');
            app.open_in_rex(thread, false);
        }
        KeyCode::Char('o') => app.open_in_rex(false, true),
        KeyCode::Char('O') => app.open_in_rex(true, true),
        _ => match app.focus {
            Focus::Rooms => match key.code {
                KeyCode::Up | KeyCode::Char('k') => app.move_room(-1),
                KeyCode::Down | KeyCode::Char('j') => app.move_room(1),
                KeyCode::Char('G') => app.move_room(app.rooms.len() as isize),
                KeyCode::Char('s') => app.toggle_room_order(),
                KeyCode::Char('e') => app.next_space(),
                KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                    app.focus = Focus::Timeline;
                }
                _ => {}
            },
            // Salon où je suis invité : accepter ou refuser, rien d'autre.
            Focus::Timeline if app.current_invite().is_some() => match key.code {
                KeyCode::Enter | KeyCode::Char('y') => app.answer_invite(true),
                KeyCode::Delete | KeyCode::Char('x') => app.answer_invite(false),
                KeyCode::Left | KeyCode::Esc | KeyCode::Char('h') => app.leave_timeline(),
                _ => {}
            },
            Focus::Timeline => match key.code {
                KeyCode::Up | KeyCode::Char('k') => app.move_selection(-1),
                KeyCode::Down | KeyCode::Char('j') => app.move_selection(1),
                KeyCode::Home => app.select_edge(false),
                KeyCode::End | KeyCode::Char('G') => app.select_edge(true),
                KeyCode::Char('y') => app.yank(),
                KeyCode::Char('u') if !ctrl => app.open_link(),
                KeyCode::PageUp => app.scroll_by(-10),
                KeyCode::PageDown => app.scroll_by(10),
                KeyCode::Enter if app.selected_failed() => app.resend(),
                KeyCode::Enter | KeyCode::Char(' ') => app.toggle_thread(),
                KeyCode::Char('r') => app.start_reply(),
                KeyCode::Char('R') => app.start_quote(),
                KeyCode::Char('+') => app.start_react(),
                KeyCode::Char('a') => app.start_attach(),
                KeyCode::Char('d') => app.download_selected(),
                KeyCode::Char('e') => app.start_edit(),
                KeyCode::Delete | KeyCode::Char('x') => app.start_delete(),
                KeyCode::Char('i') => app.start_room_message(),
                KeyCode::Char('n') => app.next_unread_thread(),
                KeyCode::Char('b') => app.go_back(),
                KeyCode::Left | KeyCode::Esc | KeyCode::Char('h') => app.leave_timeline(),
                _ => {}
            },
        },
    }
}

/// Ctrl+W : efface le mot précédent (et les espaces qui le suivent).
fn delete_word(text: &mut String) {
    let trimmed = text.trim_end().len();
    text.truncate(trimmed);
    let cut = text
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    text.truncate(cut);
}

#[cfg(test)]
mod tests {
    #[test]
    fn effacer_le_mot_precedent() {
        let mut text = "bonjour à tous  ".to_owned();
        super::delete_word(&mut text);
        assert_eq!(text, "bonjour à ");
        super::delete_word(&mut text);
        assert_eq!(text, "bonjour ");
        super::delete_word(&mut text);
        assert_eq!(text, "");
    }
}
