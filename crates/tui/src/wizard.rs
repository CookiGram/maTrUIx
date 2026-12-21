//! Assistant de première connexion : lancé par la fenêtre principale quand le
//! fichier de configuration n'existe pas encore. Il demande le serveur, le
//! vérifie (découverte du homeserver et de MAS), fait confirmer la page publique
//! du client, puis écrit le fichier. Aucun mot de passe : la connexion elle-même
//! se fera par MAS dans le navigateur (SSO).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use config::{Config, DEFAULT_PUBLIC_PAGE};
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Wrap};
use session::Discovery;

use crate::ui::theme;

const OK: Color = Color::Rgb(90, 200, 120);
const BAD: Color = Color::Rgb(230, 100, 100);

pub enum Outcome {
    Saved(Config),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Server,
    Checking,
    Found,
    Page,
    Summary,
}

struct Wizard {
    path: PathBuf,
    step: Step,
    server: String,
    page: String,
    found: Option<Discovery>,
    error: Option<String>,
    pending: Option<Receiver<Result<Discovery, String>>>,
}

pub fn run(terminal: &mut DefaultTerminal, path: &Path) -> std::io::Result<Outcome> {
    let mut w = Wizard {
        path: path.to_owned(),
        step: Step::Server,
        server: String::new(),
        page: DEFAULT_PUBLIC_PAGE.to_owned(),
        found: None,
        error: None,
        pending: None,
    };
    let mut dirty = true;
    loop {
        if dirty {
            terminal.draw(|f| w.draw(f))?;
            dirty = false;
        }
        // Résultat de la vérification, fait dans un fil à part.
        if let Some(result) = w.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            w.pending = None;
            match result {
                Ok(found) => {
                    w.error = found.issuer.is_none().then(|| {
                        "Ce serveur n'annonce pas de connexion MAS (OAuth 2.0).".to_owned()
                    });
                    w.found = Some(found);
                    w.step = Step::Found;
                }
                Err(e) => {
                    w.error = Some(e);
                    w.step = Step::Server;
                }
            }
            dirty = true;
        }
        // Attente courte seulement pendant la vérification ; rien n'est
        // redessiné tant que rien ne change.
        let wait = Duration::from_millis(if w.pending.is_some() { 50 } else { 500 });
        if !event::poll(wait)? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                dirty = true;
                if let Some(outcome) = w.key(key) {
                    return Ok(outcome);
                }
            }
            Event::Resize(..) => dirty = true,
            _ => {}
        }
    }
}

impl Wizard {
    fn key(&mut self, key: KeyEvent) -> Option<Outcome> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return matches!(key.code, KeyCode::Char('c')).then_some(Outcome::Quit);
        }
        match (self.step, key.code) {
            (Step::Server, KeyCode::Esc) => return Some(Outcome::Quit),
            (Step::Server, KeyCode::Enter) if !self.server.trim().is_empty() => self.check(),
            (Step::Server, KeyCode::Backspace) => {
                self.server.pop();
            }
            (Step::Server, KeyCode::Char(c)) => {
                self.server.push(c);
                self.error = None;
            }
            (Step::Checking, KeyCode::Esc) => {
                self.pending = None;
                self.step = Step::Server;
            }
            (Step::Found, KeyCode::Esc) => {
                self.error = None;
                self.step = Step::Server;
            }
            (Step::Found, KeyCode::Enter) if self.issuer().is_some() => self.step = Step::Page,
            (Step::Page, KeyCode::Esc) => {
                self.error = None;
                self.step = Step::Found;
            }
            (Step::Page, KeyCode::Enter) => {
                if self.page.trim().starts_with("https://") {
                    self.error = None;
                    self.step = Step::Summary;
                } else {
                    self.error = Some("La page doit être une adresse https://".to_owned());
                }
            }
            (Step::Page, KeyCode::Backspace) => {
                self.page.pop();
            }
            (Step::Page, KeyCode::Char(c)) => self.page.push(c),
            (Step::Summary, KeyCode::Esc) => self.step = Step::Page,
            (Step::Summary, KeyCode::Enter) => {
                let config = self.config()?;
                match config::save(&self.path, &config) {
                    Ok(()) => return Some(Outcome::Saved(config)),
                    Err(e) => self.error = Some(format!("Écriture impossible : {e}")),
                }
            }
            _ => {}
        }
        None
    }

    fn check(&mut self) {
        let (tx, rx) = mpsc::channel();
        let server = self.server.trim().to_owned();
        std::thread::spawn(move || {
            let _ = tx.send(session::discover(&server));
        });
        self.pending = Some(rx);
        self.error = None;
        self.found = None;
        self.step = Step::Checking;
    }

    fn issuer(&self) -> Option<&str> {
        self.found.as_ref()?.issuer.as_deref()
    }

    fn config(&self) -> Option<Config> {
        let found = self.found.as_ref()?;
        Some(Config {
            server: config::Server {
                name: self.server.trim().to_owned(),
                homeserver: found.homeserver.clone(),
                issuer: found.issuer.clone()?,
            },
            client: config::Client {
                public_page: self.page.trim().to_owned(),
            },
            account: None,
            display: config::Display::default(),
            call: config::Call::default(),
        })
    }

    fn draw(&self, f: &mut Frame) {
        let area = f.area();
        f.render_widget(Clear, area);
        f.render_widget(Block::new().style(Style::new().bg(theme::app_bg())), area);
        let w = area.width.saturating_sub(4).min(76);
        let h = area.height.saturating_sub(2).min(20);
        let card = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(theme::accent()))
            .style(Style::new().bg(theme::card_bg()))
            .title(Line::from(vec![
                Span::styled(
                    " maTrUIx ",
                    Style::new().fg(OK).add_modifier(Modifier::BOLD),
                ),
                Span::styled("· première connexion ", Style::new().fg(theme::text())),
            ]));
        let inner = block.inner(card).inner(ratatui::layout::Margin::new(2, 1));
        f.render_widget(block, card);

        let mut lines = vec![self.steps(), Line::raw("")];
        let mut field: Option<(usize, &str)> = None;
        match self.step {
            Step::Server | Step::Checking => {
                lines.push(text("Quel est ton serveur Matrix ?"));
                lines.push(dim(
                    "Son nom (exemple.org) ou son adresse (https://matrix.exemple.org).",
                ));
                lines.push(Line::raw(""));
                field = Some((lines.len(), &self.server));
                lines.push(Line::raw(""));
                lines.push(Line::raw(""));
                if self.step == Step::Checking {
                    lines.push(Line::styled(
                        "Recherche du serveur et de sa connexion MAS…",
                        Style::new().fg(theme::unread()),
                    ));
                }
            }
            Step::Found => {
                let found = self.found.as_ref();
                lines.push(text(&format!("Serveur « {} »", self.server.trim())));
                lines.push(Line::raw(""));
                if let Some(found) = found {
                    lines.push(check(true, "Homeserver", &found.homeserver));
                    lines.push(check(
                        found.issuer.is_some(),
                        "Connexion MAS (SSO dans le navigateur)",
                        found.issuer.as_deref().unwrap_or("absente"),
                    ));
                    lines.push(check(
                        found.sliding_sync,
                        "Synchronisation simplifiée",
                        if found.sliding_sync {
                            "disponible"
                        } else {
                            "absente"
                        },
                    ));
                }
                lines.push(Line::raw(""));
                lines.push(dim(
                    "Aucun mot de passe ici : tu te connecteras par ton SSO, dans le navigateur.",
                ));
            }
            Step::Page => {
                lines.push(text("Page publique du client"));
                lines.push(dim(
                    "MAS la demande pour enregistrer le client ; la page du dépôt suffit.",
                ));
                lines.push(Line::raw(""));
                field = Some((lines.len(), &self.page));
            }
            Step::Summary => {
                if let Some(config) = self.config() {
                    lines.push(text("Prêt à enregistrer :"));
                    lines.push(Line::raw(""));
                    lines.push(pair("Serveur", &config.server.name));
                    lines.push(pair("Homeserver", &config.server.homeserver));
                    lines.push(pair("MAS", &config.server.issuer));
                    lines.push(pair("Page du client", &config.client.public_page));
                    lines.push(Line::raw(""));
                    lines.push(pair("Fichier", &self.path.display().to_string()));
                }
            }
        }
        if let Some(error) = &self.error {
            lines.push(Line::raw(""));
            lines.push(Line::styled(format!("✗ {error}"), Style::new().fg(BAD)));
        }
        let body = Rect::new(
            inner.x,
            inner.y,
            inner.width,
            inner.height.saturating_sub(1),
        );
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);

        // Champ de saisie, avec le curseur du terminal à la fin du texte.
        if let Some((row, value)) = field {
            let y = body.y + row as u16;
            if y < body.bottom() {
                let input = Rect::new(body.x, y, body.width, 1);
                let shown: String = {
                    let max = usize::from(input.width.saturating_sub(3));
                    let n = value.chars().count();
                    value.chars().skip(n.saturating_sub(max)).collect()
                };
                f.render_widget(
                    Paragraph::new(format!(" {shown}"))
                        .style(Style::new().bg(theme::composer_bg()).fg(theme::text())),
                    input,
                );
                if self.step != Step::Checking {
                    let x = input.x + 1 + shown.chars().count() as u16;
                    f.set_cursor_position(Position::new(x.min(input.right() - 1), y));
                }
            }
        }

        let hints: &[(&str, &str)] = match self.step {
            Step::Server => &[("entrée", "vérifier"), ("échap", "quitter")],
            Step::Checking => &[("échap", "annuler")],
            Step::Found if self.issuer().is_some() => {
                &[("entrée", "continuer"), ("échap", "corriger")]
            }
            Step::Found => &[("échap", "corriger")],
            Step::Page => &[("entrée", "continuer"), ("échap", "retour")],
            Step::Summary => &[("entrée", "enregistrer"), ("échap", "retour")],
        };
        let mut spans = Vec::new();
        for (k, label) in hints {
            spans.push(Span::styled(
                format!("{k} "),
                Style::new().fg(theme::accent()),
            ));
            spans.push(Span::styled(
                format!("{label}   "),
                Style::new().fg(theme::dim()),
            ));
        }
        f.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1),
        );
    }

    fn steps(&self) -> Line<'static> {
        let current = match self.step {
            Step::Server | Step::Checking => 0,
            Step::Found => 1,
            Step::Page => 2,
            Step::Summary => 3,
        };
        let names = ["Serveur", "Vérification", "Page du client", "Enregistrer"];
        let mut spans = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let (mark, style) = if i < current {
                ("✓", Style::new().fg(OK))
            } else if i == current {
                (
                    "●",
                    Style::new()
                        .fg(theme::accent())
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                ("○", Style::new().fg(theme::dim()))
            };
            spans.push(Span::styled(format!("{mark} {name}"), style));
            if i + 1 < names.len() {
                spans.push(Span::styled("  ─  ", Style::new().fg(theme::border())));
            }
        }
        Line::from(spans)
    }
}

fn text(s: &str) -> Line<'static> {
    Line::styled(
        s.to_owned(),
        Style::new().fg(theme::text()).add_modifier(Modifier::BOLD),
    )
}

fn dim(s: &str) -> Line<'static> {
    Line::styled(s.to_owned(), Style::new().fg(theme::dim()))
}

fn check(ok: bool, label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            if ok { "✓ " } else { "✗ " },
            Style::new().fg(if ok { OK } else { BAD }),
        ),
        Span::styled(format!("{label} : "), Style::new().fg(theme::text())),
        Span::styled(value.to_owned(), Style::new().fg(theme::dim())),
    ])
}

fn pair(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label:<15}"), Style::new().fg(theme::dim())),
        Span::styled(value.to_owned(), Style::new().fg(theme::text())),
    ])
}

#[derive(Clone, PartialEq, Eq)]
enum LoginState {
    Ready,
    Waiting,
    Failed(String),
}

/// Écran de connexion : ouvre la page de connexion de MAS (ton SSO) dans le
/// navigateur et attend le retour. En cas de succès, le compte est noté dans le
/// fichier de configuration (la session, elle, va dans le Trousseau).
pub fn login(
    terminal: &mut DefaultTerminal,
    path: &Path,
    config: Config,
) -> std::io::Result<Outcome> {
    let mut state = LoginState::Ready;
    let mut pending: Option<Receiver<Result<String, String>>> = None;
    let mut dirty = true;
    loop {
        if dirty {
            terminal.draw(|f| draw_login(f, &config, &state))?;
            dirty = false;
        }
        if let Some(result) = pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            pending = None;
            match result {
                Ok(user) => {
                    let mut config = config.clone();
                    config.account = Some(config::Account { user });
                    return match config::save(path, &config) {
                        Ok(()) => Ok(Outcome::Saved(config)),
                        Err(e) => {
                            state = LoginState::Failed(format!("Écriture impossible : {e}"));
                            dirty = true;
                            continue;
                        }
                    };
                }
                Err(e) => state = LoginState::Failed(e),
            }
            dirty = true;
        }
        let wait = Duration::from_millis(if pending.is_some() { 100 } else { 500 });
        if !event::poll(wait)? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                let ctrl_c =
                    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c');
                match key.code {
                    _ if ctrl_c => return Ok(Outcome::Quit),
                    KeyCode::Esc => return Ok(Outcome::Quit),
                    KeyCode::Enter if pending.is_none() => {
                        let (tx, rx) = mpsc::channel();
                        let config = config.clone();
                        std::thread::spawn(move || {
                            let result = session::login(&config, |url| {
                                rex_adapter::open_url(url).map_err(|e| e.to_string())
                            });
                            let _ = tx.send(result);
                        });
                        pending = Some(rx);
                        state = LoginState::Waiting;
                        dirty = true;
                    }
                    _ => {}
                }
            }
            Event::Resize(..) => dirty = true,
            _ => {}
        }
    }
}

fn draw_login(f: &mut Frame, config: &Config, state: &LoginState) {
    let area = f.area();
    f.render_widget(Clear, area);
    f.render_widget(Block::new().style(Style::new().bg(theme::app_bg())), area);
    let w = area.width.saturating_sub(4).min(76);
    let h = area.height.saturating_sub(2).min(16);
    let card = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()))
        .title(Line::from(vec![
            Span::styled(
                " maTrUIx ",
                Style::new().fg(OK).add_modifier(Modifier::BOLD),
            ),
            Span::styled("· connexion ", Style::new().fg(theme::text())),
        ]));
    let inner = block.inner(card).inner(ratatui::layout::Margin::new(2, 1));
    f.render_widget(block, card);

    let mut lines = vec![
        text(&format!("Connexion à « {} »", config.server.name)),
        Line::raw(""),
        dim("Par ton SSO, dans le navigateur : aucun mot de passe n'est saisi ici."),
        dim("Pour les premiers essais, connecte-toi avec le compte de test."),
        Line::raw(""),
    ];
    match state {
        LoginState::Ready => {}
        LoginState::Waiting => {
            lines.push(Line::styled(
                "Page de connexion ouverte dans le navigateur : termine la connexion là-bas…",
                Style::new().fg(theme::unread()),
            ));
        }
        LoginState::Failed(e) => {
            lines.push(Line::styled(format!("✗ {e}"), Style::new().fg(BAD)));
        }
    }
    let body = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(1),
    );
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
    let hints: &[(&str, &str)] = match state {
        LoginState::Ready => &[("entrée", "ouvrir le navigateur"), ("échap", "quitter")],
        LoginState::Waiting => &[("échap", "quitter")],
        LoginState::Failed(_) => &[("entrée", "réessayer"), ("échap", "quitter")],
    };
    let mut spans = Vec::new();
    for (k, label) in hints {
        spans.push(Span::styled(
            format!("{k} "),
            Style::new().fg(theme::accent()),
        ));
        spans.push(Span::styled(
            format!("{label}   "),
            Style::new().fg(theme::dim()),
        ));
    }
    f.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1),
    );
}
