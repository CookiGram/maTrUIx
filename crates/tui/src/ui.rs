//! Cadre de l'écran (liste des conversations, conversation, champ de rédaction,
//! raccourcis) et outils communs aux styles de conversation.
//!
//! N'écrit rien de plus que l'état : ni horloge ni animation, pour que Rex ne
//! signale du contenu « non vu » que lorsqu'il y a vraiment du nouveau.

use engine::{Target, UserId};
use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

use crate::app::{App, Focus, LineKind, TimelineStyle};
use crate::avatars::{AvatarSize, room_key};
use crate::cards;

pub(crate) use crate::theme;

const PALETTE: [Color; 6] = [
    Color::Rgb(100, 150, 230),
    Color::Rgb(230, 120, 100),
    Color::Rgb(100, 190, 130),
    Color::Rgb(190, 130, 220),
    Color::Rgb(230, 175, 70),
    Color::Rgb(90, 190, 200),
];

pub fn color_of(user: &UserId) -> Color {
    // Les personnes fictives gardent la couleur de leur avatar.
    let local = if user.0.ends_with(":fictif") {
        crate::avatars::local_part(&user.0)
    } else {
        String::new()
    };
    match local.as_str() {
        "alice" => return PALETTE[0],
        "bob" => return PALETTE[1],
        "chloe" => return PALETTE[2],
        "moi" => return PALETTE[3],
        _ => {}
    }
    let hash = user
        .0
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    PALETTE[hash as usize % PALETTE.len()]
}

/// Coupe le texte en lignes d'au plus `width` caractères, aux espaces si possible.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let needed =
            current.chars().count() + usize::from(!current.is_empty()) + word.chars().count();
        if needed > width && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
        while current.chars().count() > width {
            let head: String = current.chars().take(width).collect();
            current = current.chars().skip(width).collect();
            lines.push(head);
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

pub fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn pad_to(text: &str, width: usize) -> String {
    let count = text.chars().count();
    format!("{text}{}", " ".repeat(width.saturating_sub(count)))
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}

/// Ligne de séparation centrée : `──── texte ────`.
pub fn separator(label: &str, width: usize, color: Color) -> Line<'static> {
    let label = format!(" {label} ");
    let side = width.saturating_sub(label.chars().count() + 2) / 2;
    Line::from(vec![
        Span::styled(
            format!(" {}", "─".repeat(side)),
            Style::new().fg(theme::border()),
        ),
        Span::styled(label, Style::new().fg(color).add_modifier(Modifier::BOLD)),
        Span::styled("─".repeat(side), Style::new().fg(theme::border())),
    ])
}

/// Un avatar à placer : ligne de la conversation, colonne, image.
#[derive(Debug)]
pub struct AvatarSlot {
    pub line: usize,
    pub col: u16,
    pub key: String,
    pub size: AvatarSize,
}

/// Aperçu d'image : position et taille en cellules.
#[derive(Debug, Clone)]
pub struct ImageSlot {
    pub line: usize,
    pub col: u16,
    pub width: u16,
    pub height: u16,
    pub path: String,
}

/// Taille d'un aperçu en cellules (une cellule est environ deux fois plus
/// haute que large), dans la limite de `max_cols` colonnes et 14 lignes.
pub fn preview_cells(a: &engine::Attachment, max_cols: usize) -> (u16, u16) {
    let cols = max_cols.clamp(8, 48) as u32;
    let (w, h) = match (a.width, a.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
        _ => (4, 3),
    };
    let mut rows = (cols * h / w / 2).clamp(3, 14);
    let cols = if rows == 14 {
        (rows * 2 * w / h).clamp(8, cols)
    } else {
        cols
    };
    if rows < 3 {
        rows = 3;
    }
    (cols as u16, rows as u16)
}

/// « 🖼 photo.png · 1,2 Mo · d ouvrir »
pub fn attachment_label(a: &engine::Attachment) -> String {
    let icon = match a.kind {
        engine::AttachmentKind::Image => "🖼",
        engine::AttachmentKind::Video => "🎬",
        engine::AttachmentKind::Audio => "🎵",
        engine::AttachmentKind::File => "📎",
    };
    let size = a
        .size
        .map(human_size)
        .map(|s| format!(" · {s}"))
        .unwrap_or_default();
    let action = if a.source.is_empty() {
        " · envoi…"
    } else {
        " · d ouvrir"
    };
    format!("{icon} {}{size}{action}", a.name)
}

fn human_size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} o"),
        1_000..1_000_000 => format!("{} ko", bytes / 1_000),
        _ => format!("{:.1} Mo", bytes as f64 / 1e6).replace('.', ","),
    }
}

/// Conversation mise en lignes par un style.
#[derive(Debug, Default)]
pub struct Timeline {
    pub lines: Vec<Line<'static>>,
    pub kinds: Vec<LineKind>,
    /// Première ligne de chaque message principal.
    pub header_line: Vec<usize>,
    /// Dernière ligne à garder visible quand le message est sélectionné (sans les réponses).
    pub block_end: Vec<usize>,
    pub composer_line: Option<usize>,
    pub avatars: Vec<AvatarSlot>,
    /// Aperçus d'images à placer (lignes réservées dans la conversation).
    pub images: Vec<ImageSlot>,
    /// Première et dernière ligne de chaque réponse affichée (message, rang).
    pub reply_lines: HashMap<(usize, usize), (usize, usize)>,
}

impl Timeline {
    pub fn push(&mut self, kind: LineKind, line: Line<'static>) {
        self.lines.push(line);
        self.kinds.push(kind);
    }

    /// Conversation plus courte que la vue : la pousse en bas, comme une messagerie.
    pub fn anchor_bottom(&mut self, height: usize) {
        let pad = height.saturating_sub(self.lines.len());
        if pad == 0 {
            return;
        }
        let mut lines = vec![Line::raw(""); pad];
        lines.append(&mut self.lines);
        self.lines = lines;
        let mut kinds = vec![LineKind::Padding; pad];
        kinds.append(&mut self.kinds);
        self.kinds = kinds;
        for line in self.header_line.iter_mut().chain(self.block_end.iter_mut()) {
            *line += pad;
        }
        if let Some(line) = self.composer_line.as_mut() {
            *line += pad;
        }
        for slot in &mut self.avatars {
            slot.line += pad;
        }
        for slot in &mut self.images {
            slot.line += pad;
        }
    }

    pub fn image(&mut self, line: usize, col: u16, size: (u16, u16), path: String) {
        self.images.push(ImageSlot {
            line,
            col,
            width: size.0,
            height: size.1,
            path,
        });
    }

    pub fn avatar(&mut self, line: usize, col: u16, key: String, size: AvatarSize) {
        self.avatars.push(AvatarSlot {
            line,
            col,
            key,
            size,
        });
    }
}

pub fn render_avatar(frame: &mut Frame, app: &App, key: &str, size: AvatarSize, x: u16, y: u16) {
    let (w, h) = size.cells();
    let area = Rect::new(x, y, w, h).intersection(frame.area());
    if area.is_empty() {
        return;
    }
    if app
        .avatars
        .render(frame, key, app.engine.avatar(key), size, area)
    {
        return;
    }
    // Pas d'image : initiales sur la couleur de la personne ou du salon.
    let (name, color) = if key.starts_with('!') {
        let id = engine::RoomId(key.to_owned());
        let name = app.engine.room(&id).map(|r| r.name.clone());
        (name.unwrap_or_default(), room_color(&id))
    } else {
        let id = UserId(key.to_owned());
        (app.engine.display_name(&id).to_owned(), color_of(&id))
    };
    let letters = initials(&name, if w >= 4 { 2 } else { 1 });
    let style = Style::new()
        .bg(color)
        .fg(Color::Rgb(250, 250, 252))
        .add_modifier(Modifier::BOLD);
    let mut lines = vec![Line::raw(""); usize::from(area.height)];
    lines[usize::from(area.height.saturating_sub(1)) / 2] = Line::raw(letters);
    frame.render_widget(
        Paragraph::new(lines)
            .style(style)
            .alignment(ratatui::layout::Alignment::Center),
        area,
    );
}

/// « Alice Martin » → « AM » ; « @bob:serveur » → « B ».
fn initials(name: &str, max: usize) -> String {
    name.trim_start_matches(['@', '!', '#'])
        .split(|c: char| c.is_whitespace() || c == ':' || c == '-' || c == '_' || c == '.')
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(max)
        .flat_map(char::to_uppercase)
        .collect()
}

fn panel(title: String, focused: bool, bg: Color) -> Block<'static> {
    Block::bordered()
        .style(Style::new().bg(bg))
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if focused {
            theme::accent()
        } else {
            theme::border()
        }))
        .title(Span::styled(
            title,
            Style::new().add_modifier(Modifier::BOLD),
        ))
}

/// Pastille emoji proche d'une couleur de la palette : un titre d'onglet ne peut
/// pas porter d'image (Rex ignore OSC 1), seulement du texte.
fn color_badge(color: Color) -> &'static str {
    match PALETTE.iter().position(|c| *c == color) {
        Some(0) => "🟦",
        Some(1) => "🟥",
        Some(2) => "🟩",
        Some(3) => "🟪",
        Some(4) => "🟧",
        Some(5) => "🩵",
        _ => "⬜",
    }
}

/// Titre de l'onglet Rex : le cochon pour la fenêtre principale ; pour un onglet
/// ouvert sur une cible, la pastille du salon et son nom, ou le fil.
pub fn window_title(app: &App, target: Option<&Target>) -> String {
    let Some(target) = target else {
        return String::from("🐷 maTrUIx");
    };
    let Some(room) = app.engine.room(target.room()) else {
        return String::from("🐷 maTrUIx");
    };
    let badge = color_badge(room_color(&room.id));
    match target {
        Target::Room(_) => format!("{badge} {}", room.name),
        Target::Thread(_, root) => {
            let excerpt = room
                .main()
                .iter()
                .find(|m| &m.id == root)
                .map(|m| truncate(&m.body, 32))
                .unwrap_or_default();
            format!("🧵 {} › {excerpt}", room.name)
        }
    }
}

/// Couleur propre à un salon (celle de son avatar pour les salons fictifs).
pub fn room_color(room: &engine::RoomId) -> Color {
    let local = if room.0.ends_with(":fictif") {
        crate::avatars::local_part(&room.0)
    } else {
        String::new()
    };
    match local.as_str() {
        "salon-a" => PALETTE[5],
        "salon-b" => PALETTE[4],
        _ => {
            let hash = room
                .0
                .bytes()
                .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
            PALETTE[hash as usize % PALETTE.len()]
        }
    }
}

/// Mélange `color` dans `base` à hauteur de `amount` (0 à 1).
fn mix(color: Color, base: Color, amount: f32) -> Color {
    match (color, base) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let m = |a: u8, b: u8| (f32::from(a) * amount + f32::from(b) * (1.0 - amount)) as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        _ => base,
    }
}

/// Bandeau en tête de conversation : avatar, nom, sujet, membres, non-lus,
/// sur un fond teinté de la couleur du salon.
fn draw_room_band(frame: &mut Frame, app: &App, room: &engine::Room, area: Rect) {
    let color = room_color(&room.id);
    let bg = mix(color, theme::timeline_bg(), 0.30);
    frame.render_widget(Block::new().style(Style::new().bg(bg)), area);

    // Membres : auteurs des messages et des réponses, dans l'ordre d'apparition.
    let mut members: Vec<&UserId> = room.members.iter().collect();
    for message in room.main().iter().filter(|_| room.members.is_empty()) {
        for sender in std::iter::once(&message.sender)
            .chain(room.thread(&message.id).iter().map(|r| &r.sender))
        {
            if !members.contains(&sender) {
                members.push(sender);
            }
        }
    }

    let stripe = Span::styled("▌", Style::new().fg(color).bg(bg));
    let mut first = vec![
        stripe.clone(),
        Span::raw("      "),
        Span::styled(
            match app.pinned_thread() {
                Some(_) => format!("🧵 Fil · {}", room.name),
                None => room.name.clone(),
            },
            Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
        ),
    ];
    let unread = room.unread_main();
    let threads = room.unread_threads();
    if unread > 0 {
        first.push(Span::raw("  "));
        first.push(Span::styled(
            format!(" {} ", plural(unread, "non lu", "non lus")),
            Style::new().bg(theme::unread()).fg(Color::Black),
        ));
    }
    if threads > 0 {
        first.push(Span::raw(" "));
        first.push(Span::styled(
            format!(" ↳ {} ", plural(threads, "fil actif", "fils actifs")),
            Style::new().bg(theme::accent()).fg(Color::Black),
        ));
    }
    // Appel en cours (et qui y est), ou salon vidéo : on le rejoint avec C.
    if !room.call.is_empty() || room.video {
        let who: Vec<&str> = room
            .call
            .iter()
            .map(|u| {
                let name = app.engine.display_name(u);
                name.split_whitespace().next().unwrap_or(name)
            })
            .collect();
        let label = if who.is_empty() {
            " 📹 Salon vidéo · C pour entrer ".to_owned()
        } else {
            format!(
                " 📞 Appel en cours · {} · C pour rejoindre ",
                who.join(", ")
            )
        };
        first.push(Span::raw(" "));
        first.push(Span::styled(
            label,
            Style::new()
                .bg(Color::Rgb(120, 210, 140))
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    }
    let topic = if room.topic.is_empty() {
        String::from("Pas de sujet")
    } else {
        room.topic.clone()
    };
    let members_label = format!(" · {} ", plural(members.len(), "membre", "membres"));
    let max_topic = usize::from(area.width)
        .saturating_sub(7 + members_label.chars().count() + 3 * members.len() + 2);
    let topic = truncate(&topic, max_topic);
    let second_prefix = 7 + topic.chars().count() + members_label.chars().count();
    let second = vec![
        stripe,
        Span::raw("      "),
        Span::styled(topic, Style::new().fg(theme::text())),
        Span::styled(
            members_label,
            Style::new().fg(mix(color, theme::text(), 0.5)),
        ),
    ];
    frame.render_widget(
        Paragraph::new(vec![Line::from(first), Line::from(second)]).style(Style::new().bg(bg)),
        area,
    );
    render_avatar(
        frame,
        app,
        &room_key(&room.id),
        AvatarSize::Large,
        area.x + 2,
        area.y,
    );
    for (k, member) in members.iter().enumerate() {
        let x = area.x + (second_prefix + 3 * k) as u16;
        if x + 2 <= area.right() {
            render_avatar(
                frame,
                app,
                &crate::avatars::user_key(member),
                AvatarSize::Small,
                x,
                area.y + 1,
            );
        }
    }
}

fn draw_rooms(frame: &mut Frame, app: &App, area: Rect) -> Rect {
    let block = panel(
        match &app.search {
            Some((query, _)) => format!(" 🔍 {query}▏ "),
            None => match app.space_name() {
                Some(space) => format!(" {space} "),
                None => " Conversations ".into(),
            },
        },
        app.focus == Focus::Rooms,
        theme::sidebar_bg(),
    );
    let panel_inner = block.inner(area);
    frame.render_widget(block, area);

    let inner = panel_inner;
    let width = usize::from(inner.width);
    let first = app.geometry.rooms_scroll;
    let rooms = app.visible_rooms();
    let chosen = app.highlighted_room();
    let total = rooms.len();
    for (i, summary) in rooms.into_iter().enumerate().skip(first) {
        let y = inner.y + ((i - first) as u16) * 3;
        if y + 1 >= inner.bottom() {
            break;
        }
        let current = Some(i) == chosen;
        let bg = if current {
            theme::panel_sel()
        } else {
            theme::sidebar_bg()
        };
        let unread = summary.unread_main > 0 || summary.unread_threads > 0;
        let mut name_style = Style::new().bg(bg);
        if unread || current {
            name_style = name_style.add_modifier(Modifier::BOLD);
        }
        let mut pills = Vec::new();
        if summary.muted {
            pills.push(Span::styled("🔕 ", Style::new().fg(theme::dim()).bg(bg)));
        }
        if summary.in_call > 0 {
            pills.push(Span::styled(
                format!(" 📞{} ", summary.in_call),
                Style::new()
                    .bg(Color::Rgb(120, 210, 140))
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ));
            pills.push(Span::styled(" ", Style::new().bg(bg)));
        } else if summary.video {
            pills.push(Span::styled("📹 ", Style::new().bg(bg)));
        }
        if summary.invite.is_some() {
            pills.push(Span::styled(
                " ✉ invitation ",
                Style::new()
                    .bg(theme::accent())
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ));
            pills.push(Span::styled(" ", Style::new().bg(bg)));
        }
        if summary.mentions > 0 {
            pills.push(Span::styled(
                format!(" @{} ", summary.mentions),
                Style::new()
                    .bg(theme::mention())
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ));
            pills.push(Span::styled(" ", Style::new().bg(bg)));
        }
        if summary.unread_main > 0 {
            pills.push(Span::styled(
                format!(" {} ", summary.unread_main),
                Style::new()
                    .bg(theme::unread())
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if summary.unread_threads > 0 {
            if !pills.is_empty() {
                pills.push(Span::styled(" ", Style::new().bg(bg)));
            }
            pills.push(Span::styled(
                format!(" ↳{} ", summary.unread_threads),
                Style::new()
                    .bg(theme::accent())
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        let pills_width = Line::from(pills.clone()).width();
        let name = truncate(&summary.name, width.saturating_sub(6 + pills_width + 1));
        let mut first = vec![
            Span::styled("      ", Style::new().bg(bg)),
            Span::styled(name, name_style),
        ];
        let used = Line::from(first.clone()).width() + pills_width;
        first.push(Span::styled(
            " ".repeat(width.saturating_sub(used)),
            Style::new().bg(bg),
        ));
        first.extend(pills);

        let preview = app
            .engine
            .room(&summary.id)
            .and_then(|r| r.main().last())
            .map(|m| {
                let name = app.engine.display_name(&m.sender);
                let who = name.split_whitespace().next().unwrap_or(name).to_owned();
                match (&m.attachment, m.body.is_empty()) {
                    (Some(a), true) => format!("{who} : 📎 {}", a.name),
                    _ => format!("{who} : {}", crate::format::plain(&m.body)),
                }
            })
            .unwrap_or_default();
        let preview = match &summary.invite {
            Some(inviter) => format!("{inviter} t'invite"),
            None => preview,
        };
        // Quelqu'un écrit : à la place de l'aperçu, sans rien décaler.
        let typing = app.engine.typing_label(&summary.id, true);
        let (preview, tint) = if typing.is_empty() {
            (preview, theme::dim())
        } else {
            (typing, theme::accent())
        };
        let preview = pad_to(
            &truncate(&preview, width.saturating_sub(6)),
            width.saturating_sub(6),
        );
        let second = Line::from(vec![
            Span::styled("      ", Style::new().bg(bg)),
            Span::styled(preview, Style::new().fg(tint).bg(bg)),
        ]);
        frame.render_widget(
            Paragraph::new(vec![Line::from(first), second]),
            Rect::new(inner.x, y, inner.width, 2),
        );
        render_avatar(
            frame,
            app,
            &room_key(&summary.id),
            AvatarSize::Large,
            inner.x + 1,
            y,
        );
    }

    // Repères discrets quand des conversations sont hors de la colonne.
    let visible = (usize::from(inner.height) + 1) / 3;
    let below = total.saturating_sub(first + visible);
    let marks = [
        (first, area.y, format!(" ↑ {first} ")),
        (
            below,
            area.bottom().saturating_sub(1),
            format!(" ↓ {below} "),
        ),
    ];
    for (hidden, y, label) in marks {
        if hidden > 0 && area.width > 12 {
            let w = Line::raw(label.as_str()).width() as u16;
            frame.render_widget(
                Paragraph::new(Span::styled(label, Style::new().fg(theme::dim()))),
                Rect::new(area.right().saturating_sub(w + 2), y, w, 1),
            );
        }
    }

    inner
}

fn key_hints(pairs: &[(&str, &str)]) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for (key, label) in pairs {
        spans.push(Span::styled(
            format!(" {key}"),
            Style::new()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {label}  "),
            Style::new().fg(theme::dim()),
        ));
    }
    spans
}

/// Dessine la fenêtre, puis la saisie de la clé de récupération par-dessus.
pub fn draw(frame: &mut Frame, app: &mut App) {
    app.geometry.screen = frame.area();
    app.settle_threads();
    draw_main(frame, app);
    draw_reactions(frame, app);
    draw_dialog(frame, app);
    draw_recovery(frame, app);
    draw_verify(frame, app);
    draw_links(frame, app);
    draw_members(frame, app);
    draw_find(frame, app);
    draw_menu(frame, app);
    draw_assist(frame, app);
    draw_help(frame, app);
}

/// Raccourcis, par rubrique : (touches, effet). Les variantes vim suivent
/// la touche habituelle.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Se déplacer",
        &[
            ("↑↓  j k", "message ou salon précédent / suivant"),
            ("Tab", "passer de la liste à la conversation"),
            ("← →  h l", "liste des salons / conversation"),
            ("Début Fin  gg G", "premier / dernier"),
            ("PgPréc PgSuiv", "faire défiler"),
            ("Ctrl+u Ctrl+d", "demi-page vers le haut / le bas"),
            ("Ctrl+b Ctrl+f", "page vers le haut / le bas"),
            (
                "/",
                "chercher (salon : conversations, conversation : messages)",
            ),
            ("n  b", "fil non lu suivant / revenir"),
        ],
    ),
    (
        "Fils",
        &[
            ("Entrée Espace  za", "déplier ou replier le fil"),
            ("zo zc", "déplier / replier"),
            ("zR zM", "déplier / replier tous les fils"),
            ("t", "changer le sujet du salon (selon tes droits)"),
            ("r", "répondre dans le fil"),
            ("R", "répondre en citant (hors fil)"),
            ("O  Ctrl+O", "fil dans un onglet Rex (sans basculer)"),
        ],
    ),
    (
        "Écrire et agir",
        &[
            ("i", "écrire dans le salon (Échap pour finir)"),
            ("Ctrl+w Ctrl+u", "effacer le mot / la ligne en écrivant"),
            (
                "Ctrl+R Ctrl+E",
                "relire / réécrire le brouillon (Apple Intelligence, sur ce Mac)",
            ),
            ("C", "rejoindre l'appel du salon dans le navigateur"),
            ("+", "réagir (1 à 8, ou un emoji tapé)"),
            ("e", "modifier mon message"),
            ("Suppr  x", "supprimer"),
            ("y", "copier le texte du message"),
            ("u", "ouvrir un lien du message"),
            ("a  d", "joindre un fichier / ouvrir la pièce jointe"),
        ],
    ),
    (
        "Salons et affichage",
        &[
            ("o  Ctrl+o", "salon dans un onglet Rex (sans basculer)"),
            ("m", "revenir à la fenêtre principale (onglet)"),
            ("s  e", "tri des salons / espace suivant"),
            ("S  T", "style de conversation / thème suivant"),
            ("M", "couper / rétablir les alertes du salon"),
            ("w", "membres du salon, message direct"),
            ("V", "vérifier cet appareil (clé ou emoji)"),
            ("Clic droit", "menu du message ou du salon"),
            ("q", "quitter"),
        ],
    ),
];

fn draw_help(frame: &mut Frame, app: &App) {
    if !app.help {
        return;
    }
    let mut lines = Vec::new();
    for (section, keys) in HELP {
        if !lines.is_empty() {
            lines.push(Line::raw(""));
        }
        lines.push(Line::styled(
            *section,
            Style::new()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD),
        ));
        for (keys, effect) in *keys {
            lines.push(Line::from(vec![
                Span::styled(format!("  {keys:<20}"), Style::new().fg(theme::unread())),
                Span::styled(*effect, Style::new().fg(theme::text())),
            ]));
        }
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        "Une touche pour fermer",
        Style::new().fg(theme::dim()),
    ));
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(72);
    let height = (lines.len() as u16 + 2).min(area.height);
    let card = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(" Raccourcis ")
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Modification ou suppression : carte au centre.
fn draw_dialog(frame: &mut Frame, app: &App) {
    let Some(dialog) = &app.dialog else {
        return;
    };
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(76);
    let text_width = usize::from(width.saturating_sub(4)).max(10);
    let (title, mut lines) = match dialog {
        crate::app::Dialog::Edit { text, .. } => {
            let mut lines: Vec<Line> = wrap(&format!("{text}▏"), text_width)
                .into_iter()
                .map(Line::raw)
                .collect();
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                "Entrée enregistrer · Échap annuler",
                Style::new().fg(theme::dim()),
            ));
            (" Modifier le message ", lines)
        }
        crate::app::Dialog::Topic { text } => {
            let mut lines: Vec<Line> = wrap(&format!("{text}▏"), text_width)
                .into_iter()
                .map(Line::raw)
                .collect();
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                "Entrée enregistrer (visible de tous) · Échap annuler",
                Style::new().fg(theme::dim()),
            ));
            (" Sujet du salon ", lines)
        }
        crate::app::Dialog::Level { user, level } => {
            let name = app.engine.display_name(user);
            let mine = app
                .engine
                .room(app.room_id())
                .map_or(0, |r| r.level(app.engine.me()));
            let mut lines = vec![Line::raw(format!(
                "Faire de {name} : {} ?",
                crate::app::role_name(*level)
            ))];
            if *level >= mine {
                lines.push(Line::raw("Tu ne pourras plus lui retirer ces droits."));
            }
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                "Entrée confirmer · Échap annuler",
                Style::new().fg(theme::dim()),
            ));
            (" Droits d'un membre ", lines)
        }
        crate::app::Dialog::Risky { name, .. } => (
            " Fichier à vérifier ",
            vec![
                Line::raw(name.clone()),
                Line::raw(""),
                Line::raw("Ce type de fichier peut lancer un programme sur ton Mac."),
                Line::raw("Ne l'ouvre que si tu fais confiance à la personne qui l'envoie."),
                Line::raw(""),
                Line::styled(
                    "Entrée enregistrer sans ouvrir · o ouvrir quand même · Échap annuler",
                    Style::new().fg(theme::dim()),
                ),
            ],
        ),
        crate::app::Dialog::Attach { text, .. } => (
            " Joindre un fichier ",
            vec![
                Line::raw("Glisse un fichier ici, ou tape son chemin."),
                Line::styled(
                    "Laisse vide pour envoyer l'image du presse-papiers (capture).",
                    Style::new().fg(theme::dim()),
                ),
                Line::raw(""),
                Line::raw(format!("{text}▏")),
                Line::raw(""),
                Line::styled(
                    "Entrée envoyer · Échap annuler",
                    Style::new().fg(theme::dim()),
                ),
            ],
        ),
        crate::app::Dialog::Delete { author, reason, .. } => {
            let mine = author == app.engine.me();
            let who = if mine {
                "ton message".to_owned()
            } else {
                format!("le message de {}", app.engine.display_name(author))
            };
            (
                " Supprimer ",
                vec![
                    Line::raw(format!("Supprimer {who} pour tout le monde ?")),
                    Line::raw(""),
                    Line::from(vec![
                        Span::styled("Motif (facultatif) : ", Style::new().fg(theme::dim())),
                        Span::raw(format!("{reason}▏")),
                    ]),
                    Line::raw(""),
                    Line::styled(
                        "Entrée supprimer · Échap annuler",
                        Style::new().fg(theme::dim()),
                    ),
                ],
            )
        }
    };
    let max_lines = usize::from(area.height.saturating_sub(4)).max(3);
    if lines.len() > max_lines {
        lines.drain(..lines.len() - max_lines);
    }
    let height = (lines.len() as u16 + 2).min(area.height);
    let card = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(title)
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Réactions proposées par `+`, choisies par leur chiffre.
pub const QUICK_REACTIONS: [&str; 8] = ["👍", "❤️", "😂", "😮", "😢", "🎉", "✅", "👀"];

/// Choix d'une réaction : bandeau au-dessus du champ de rédaction.
fn draw_reactions(frame: &mut Frame, app: &App) {
    if !app.reacting {
        return;
    }
    let mut spans = vec![Span::styled(" Réagir  ", Style::new().fg(theme::dim()))];
    for (i, key) in QUICK_REACTIONS.iter().enumerate() {
        spans.push(Span::styled(
            format!(" {} ", i + 1),
            Style::new().fg(Color::Black).bg(theme::accent()),
        ));
        spans.push(Span::raw(format!(" {key}   ")));
    }
    spans.push(Span::styled(
        "une 2e fois : retirer · Échap",
        Style::new().fg(theme::dim()),
    ));
    let line = Line::from(spans);
    let typed = Line::from(vec![
        Span::styled(
            " ou tape / colle un emoji : ",
            Style::new().fg(theme::dim()),
        ),
        Span::styled(
            format!("{}▏", app.reaction_text),
            Style::new().fg(theme::text()),
        ),
        Span::styled(" Entrée", Style::new().fg(theme::dim())),
    ]);
    let width = (line.width() as u16 + 4).min(frame.area().width);
    let area = frame.area();
    let card = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.bottom().saturating_sub(8),
        width,
        4,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(vec![line, typed]), inner);
}

/// Membres du salon (`w`) ; Entrée ouvre un message direct.
fn draw_members(frame: &mut Frame, app: &App) {
    let Some(pick) = app.members else { return };
    let members = app.room_members();
    let me = app.engine.me();
    let room = app.engine.room(app.room_id());
    let area = frame.area();
    let height = (members.len() as u16 + 4)
        .min(area.height.saturating_sub(4))
        .max(5);
    let visible = usize::from(height.saturating_sub(4));
    let first = pick.saturating_sub(visible.saturating_sub(1));
    let mut lines = vec![Line::styled(
        format!(" {}", plural(members.len(), "membre", "membres")),
        Style::new().fg(theme::dim()),
    )];
    for (i, user) in members.iter().enumerate().skip(first).take(visible) {
        let chosen = i == pick;
        let bg = if chosen {
            theme::card_bg_sel()
        } else {
            theme::card_bg()
        };
        let mut spans = vec![
            Span::styled(" ● ", Style::new().fg(color_of(user)).bg(bg)),
            Span::styled(
                app.engine.display_name(user).to_owned(),
                Style::new()
                    .fg(theme::text())
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}", user.0),
                Style::new().fg(theme::dim()).bg(bg),
            ),
        ];
        let level = room.map_or(0, |r| r.level(user));
        if level != 0 {
            spans.insert(
                2,
                Span::styled(
                    format!("  {}", crate::app::role_name(level)),
                    Style::new().fg(theme::accent()).bg(bg),
                ),
            );
        }
        if user == me {
            spans.push(Span::styled(
                "  (moi)",
                Style::new().fg(theme::dim()).bg(bg),
            ));
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::styled(
        if room.is_some_and(|r| r.can_levels) {
            " Entrée : message direct · a admin · m modérateur · s membre"
        } else {
            " ↑↓ choisir · Entrée : message direct · Échap"
        },
        Style::new().fg(theme::dim()),
    ));
    let width = area.width.saturating_sub(4).min(70);
    let card = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(" Membres ")
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Liens visibles : les morceaux soulignés du texte d'un message, rattachés à
/// l'adresse du message qui les contient (un lien coupé par le retour à la
/// ligne garde son adresse complète).
fn link_spots(
    room: &engine::Room,
    lines: &[Line<'static>],
    kinds: &[LineKind],
    area: Rect,
) -> Vec<crate::app::LinkSpot> {
    let mut spots = Vec::new();
    for (row, (line, kind)) in lines.iter().zip(kinds).enumerate() {
        let message = match *kind {
            LineKind::Body(i) => room.main().get(i),
            LineKind::ReplyBody(i, r) => room.main().get(i).and_then(|m| room.thread(&m.id).get(r)),
            _ => None,
        };
        let Some(message) = message else { continue };
        let urls = crate::format::urls(&message.body);
        if urls.is_empty() {
            continue;
        }
        let mut x = 0u16;
        for span in &line.spans {
            let width = span.width() as u16;
            let fragment = span.content.trim();
            if span.style.add_modifier.contains(Modifier::UNDERLINED)
                && !fragment.is_empty()
                && let Some(url) = urls.iter().find(|u| u.contains(fragment))
            {
                let lead = (span.content.len() - span.content.trim_start().len()) as u16;
                spots.push(crate::app::LinkSpot {
                    row: area.y + row as u16,
                    x: area.x + x + lead,
                    width: fragment.chars().count() as u16,
                    url: url.clone(),
                });
            }
            x += width;
        }
    }
    spots
}

/// Proposition de Relire / Réécrire, à accepter ou refuser.
fn draw_assist(frame: &mut Frame, app: &App) {
    let Some(crate::app::Assist::Proposal { kind, text, .. }) = &app.assist else {
        return;
    };
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(90);
    let inner_width = usize::from(width.saturating_sub(4)).max(1);
    let body: Vec<Line> = text
        .lines()
        .flat_map(|l| wrap(l, inner_width))
        .map(|l| Line::styled(l, Style::new().fg(theme::text())))
        .collect();
    let height = (body.len() as u16 + 4).min(area.height.saturating_sub(2));
    let card = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(format!(
            " {} · proposition d'Apple Intelligence ",
            kind.label()
        ))
        .title_bottom(Line::from(vec![
            Span::styled(
                " Entrée ",
                Style::new()
                    .fg(theme::accent())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "remplacer le brouillon (sans envoyer)  ",
                Style::new().fg(theme::dim()),
            ),
            Span::styled(
                "Échap ",
                Style::new()
                    .fg(theme::accent())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("garder le mien ", Style::new().fg(theme::dim())),
        ]))
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()))
        .padding(ratatui::widgets::Padding::new(1, 1, 1, 0));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(body), inner);
}

/// Menu contextuel (clic droit), au-dessus de tout le reste.
fn draw_menu(frame: &mut Frame, app: &App) {
    let Some(menu) = &app.menu else { return };
    let card = menu.area(frame.area());
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    let lines: Vec<Line> = menu
        .items
        .iter()
        .enumerate()
        .map(|(i, (label, _))| {
            let style = if i == menu.pick {
                Style::new()
                    .fg(Color::Black)
                    .bg(theme::accent())
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(theme::text())
            };
            Line::styled(
                pad_to(&format!(" {label}"), usize::from(inner.width)),
                style,
            )
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Barre de recherche dans la conversation.
fn draw_find(frame: &mut Frame, app: &App) {
    let Some((query, pick)) = &app.find else {
        return;
    };
    let matches = app.find_matches().len();
    let count = if query.trim().is_empty() {
        String::new()
    } else if matches == 0 {
        "aucun résultat".into()
    } else {
        format!("{}/{matches}", pick + 1)
    };
    let line = Line::from(vec![
        Span::styled(" 🔍 ", Style::new().fg(theme::accent())),
        Span::styled(format!("{query}▏"), Style::new().fg(theme::text())),
        Span::styled(format!("  {count}"), Style::new().fg(theme::unread())),
        Span::styled(
            "  ↑ plus ancien · ↓ plus récent · Entrée",
            Style::new().fg(theme::dim()),
        ),
    ]);
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(80);
    let card = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.bottom().saturating_sub(7),
        width,
        3,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(" Chercher dans la conversation ")
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(line), inner);
}

/// Liens du message choisi, au choix (`u`).
fn draw_links(frame: &mut Frame, app: &App) {
    let Some(links) = &app.links else { return };
    let mut lines = vec![Line::styled(
        " Quel lien ouvrir ?",
        Style::new().fg(theme::dim()),
    )];
    for (i, url) in links.iter().take(9).enumerate() {
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {} ", i + 1),
                Style::new().fg(Color::Black).bg(theme::accent()),
            ),
            Span::styled(format!(" {url}"), Style::new().fg(theme::text())),
        ]));
    }
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(90);
    let height = lines.len() as u16 + 2;
    let card = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.bottom().saturating_sub(height + 4),
        width,
        height,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Saisie de la clé de récupération : carte au centre, texte masqué.
fn draw_recovery(frame: &mut Frame, app: &App) {
    let Some(key) = &app.recovery else {
        return;
    };
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(70);
    let height = 10.min(area.height);
    let card = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(" 🔒 Vérifier cet appareil ")
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    let dots = "•".repeat(key.chars().filter(|c| !c.is_whitespace()).count());
    let lines = vec![
        Line::raw("Colle ta clé de récupération (celle donnée par Element)"),
        Line::raw("ou tape ta phrase de récupération."),
        Line::raw(""),
        Line::from(vec![
            Span::styled(" Clé : ", Style::new().fg(theme::dim())),
            Span::raw(format!("{dots}▏")),
        ]),
        Line::raw(""),
        Line::styled(
            "Entrée valider · Échap annuler · la clé n'est pas gardée",
            Style::new().fg(theme::dim()),
        ),
        Line::styled(
            "Tab : vérifier plutôt par emoji avec une autre session (Element)",
            Style::new().fg(theme::accent()),
        ),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Vérification par emoji : attente, comparaison, résultat.
fn draw_verify(frame: &mut Frame, app: &App) {
    use engine::Verify;
    let Some(verify) = app.engine.verify() else {
        return;
    };
    let dim = Style::new().fg(theme::dim());
    let lines: Vec<Line> = match verify {
        Verify::Waiting => vec![
            Line::raw("Demande envoyée à tes autres sessions."),
            Line::raw("Accepte-la dans Element (ou lance-la depuis Element)."),
            Line::raw(""),
            Line::styled("Échap annuler", dim),
        ],
        Verify::Compare(emojis) => {
            let mut symbols = Vec::new();
            let mut names = Vec::new();
            for (symbol, name) in emojis {
                let cell = 12;
                symbols.push(Span::raw(format!("{:^w$}", symbol, w = cell - 1)));
                names.push(Span::styled(format!("{:^w$}", name, w = cell), dim));
            }
            vec![
                Line::raw("Ces emoji s'affichent-ils, dans le même ordre, sur l'autre session ?"),
                Line::raw(""),
                Line::from(symbols),
                Line::from(names),
                Line::raw(""),
                Line::styled(
                    "o : ils correspondent · n : ils diffèrent · Échap annuler",
                    dim,
                ),
            ]
        }
        Verify::Confirmed => vec![
            Line::raw("Confirmé ici : confirme aussi sur l'autre session."),
            Line::raw(""),
            Line::styled("Échap annuler", dim),
        ],
        Verify::Done => vec![
            Line::styled(
                "✓ Appareil vérifié : les messages chiffrés vont se déchiffrer.",
                Style::new().fg(theme::accent()),
            ),
            Line::raw(""),
            Line::styled("Une touche pour fermer", dim),
        ],
        Verify::Cancelled(reason) => vec![
            Line::raw(reason.clone()),
            Line::raw(""),
            Line::styled("Une touche pour fermer", dim),
        ],
    };
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(90);
    let height = (lines.len() as u16 + 2).min(area.height);
    let card = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(ratatui::widgets::Clear, card);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(" 🔒 Vérification par emoji ")
        .border_style(Style::new().fg(theme::accent()))
        .style(Style::new().bg(theme::card_bg()));
    let inner = block.inner(card);
    frame.render_widget(block, card);
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_main(frame: &mut Frame, app: &mut App) {
    // Fond de toute la fenêtre, au lieu du noir du terminal.
    frame.render_widget(
        Block::new().style(Style::new().bg(theme::app_bg())),
        frame.area(),
    );
    let [main, footer] =
        Layout::vertical([Constraint::Min(5), Constraint::Length(1)]).areas(frame.area());
    // Onglet consacré à un salon ou à un fil : la conversation seule, plein écran.
    // Dans un onglet de fil, on écrit dans le fil : pas de champ du salon en bas.
    let pinned = app.pinned.is_some();
    let thread_tab = app.pinned_thread().is_some();
    let sidebar = if pinned { 0 } else { 36 };
    let [left, right] =
        Layout::horizontal([Constraint::Length(sidebar), Constraint::Min(30)]).areas(main);
    let composer_h = if thread_tab { 0 } else { 3 };
    let [timeline_area, composer_area] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(composer_h)]).areas(right);

    let rooms_inner = if pinned {
        Rect::default()
    } else {
        // Colonne des conversations : défile pour garder le salon choisi visible.
        let inner = panel(String::new(), false, theme::sidebar_bg()).inner(left);
        let visible = (usize::from(inner.height) + 1) / 3;
        let count = app.visible_rooms().len();
        let chosen = app.highlighted_room().unwrap_or(0);
        let g = &mut app.geometry;
        if g.rooms_follow && visible > 0 {
            if chosen < g.rooms_scroll {
                g.rooms_scroll = chosen;
            } else if chosen >= g.rooms_scroll + visible {
                g.rooms_scroll = chosen + 1 - visible;
            }
        }
        g.rooms_scroll = g.rooms_scroll.min(count.saturating_sub(visible.max(1)));
        draw_rooms(frame, app, left)
    };

    // Conversation affichée ; avec un vrai serveur, les salons arrivent après
    // la première synchronisation.
    let room_id = app.room_id().clone();
    let Some(room) = app.engine.room(&room_id) else {
        let block = panel(String::new(), false, theme::timeline_bg());
        let inner = block.inner(timeline_area);
        frame.render_widget(block, timeline_area);
        let text = if !app.engine.notice().is_empty() {
            app.engine.notice()
        } else if app.engine.me().0.is_empty() {
            "Connexion au serveur…"
        } else {
            "Chargement de tes salons…"
        };
        frame.render_widget(
            Paragraph::new(Line::styled(text, Style::new().fg(theme::dim())))
                .alignment(ratatui::layout::Alignment::Center),
            Rect::new(inner.x, inner.y + inner.height / 2, inner.width, 1),
        );
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" {}", app.status),
                Style::new().fg(theme::dim()),
            )),
            footer,
        );
        app.geometry.rooms_inner = rooms_inner;
        return;
    };
    let reply_choice = app.selected_reply();
    let ui = app.room_ui();
    let block = panel(
        String::new(),
        app.focus == Focus::Timeline,
        theme::timeline_bg(),
    );
    // Bandeau du salon (2 lignes) puis une ligne d'air, puis la conversation.
    let full = block.inner(timeline_area);
    let band_h = if full.height >= 8 { 2 } else { 0 };
    let band = Rect::new(full.x, full.y, full.width, band_h);
    let gap = if band_h > 0 { 1 } else { 0 };
    let inner = Rect::new(
        full.x,
        full.y + band_h + gap,
        full.width,
        full.height.saturating_sub(band_h + gap),
    );
    let height = usize::from(inner.height);
    if let Some(inviter) = room.invite.clone() {
        frame.render_widget(block, timeline_area);
        let lines = vec![
            Line::raw(""),
            Line::styled(
                format!("✉ {inviter} t'invite dans « {} »", room.name),
                Style::new().fg(theme::text()).add_modifier(Modifier::BOLD),
            ),
            Line::raw(""),
            Line::styled(
                "Entrée (ou y) : accepter · Suppr (ou x) : refuser",
                Style::new().fg(theme::accent()),
            ),
            Line::styled(
                "Les messages s'afficheront une fois l'invitation acceptée.",
                Style::new().fg(theme::dim()),
            ),
        ];
        frame.render_widget(
            Paragraph::new(lines).alignment(ratatui::layout::Alignment::Center),
            inner,
        );
        return;
    }
    let mut t = match app.style {
        TimelineStyle::Cards | TimelineStyle::Bubbles | TimelineStyle::Flow => {
            cards::build(app, room, ui, usize::from(inner.width))
        }
    };
    t.anchor_bottom(height);

    let mut scroll = ui.scroll;
    if let Some((kind, delta)) = ui.anchor
        && let Some(p) = t.kinds.iter().position(|k| *k == kind)
    {
        scroll = p + delta;
    }
    if let Some(i) = ui.scroll_to.filter(|&i| i < t.header_line.len()) {
        scroll = t.header_line[i].saturating_sub(1);
    } else if ui.follow && !t.header_line.is_empty() {
        let sel = ui.selected.min(t.header_line.len() - 1);
        let reply = reply_choice.and_then(|r| t.reply_lines.get(&(sel, r)).copied());
        let (top, bottom) = match (t.composer_line, reply) {
            (Some(c), _) => (c.saturating_sub(1), c + 1),
            (None, Some((first, last))) => (first, last),
            (None, None) => (t.header_line[sel], t.block_end[sel]),
        };
        if top < scroll {
            scroll = top;
        }
        if bottom >= scroll + height {
            scroll = (bottom + 1).saturating_sub(height).min(top);
        }
    }
    scroll = scroll.min(t.lines.len().saturating_sub(height));

    // Repères : fils actifs au-dessus, nouveaux messages en dessous.
    let threads_above = t
        .header_line
        .iter()
        .enumerate()
        .filter(|&(i, &line)| line < scroll && room.unread_in_thread(&room.main()[i].id) > 0)
        .count();
    let new_below = t
        .header_line
        .iter()
        .enumerate()
        .filter(|&(i, &line)| line >= scroll + height && !room.is_main_read(i))
        .count();
    let mut block = block;
    if threads_above > 0 {
        block = block.title_top(
            Line::styled(
                format!(
                    " ↑ {} plus haut · n ",
                    plural(threads_above, "fil actif", "fils actifs")
                ),
                Style::new().fg(theme::unread()),
            )
            .right_aligned(),
        );
    }
    let mut typing = app.engine.typing_label(&room.id, false);
    if !typing.is_empty() {
        // Place gardée pour « N nouveaux messages » s'il est affiché ; prénoms
        // seulement si la fenêtre est étroite.
        let kept = if new_below > 0 { 32 } else { 6 };
        let max = usize::from(timeline_area.width)
            .saturating_sub(kept)
            .max(12);
        if typing.chars().count() > max {
            typing = app.engine.typing_label(&room.id, true);
        }
        block = block.title_bottom(Line::styled(
            format!(" ✎ {} ", truncate(&typing, max)),
            Style::new().fg(theme::accent()),
        ));
    }
    if new_below > 0 {
        block = block.title_bottom(
            Line::styled(
                format!(
                    " {} ↓ ",
                    plural(new_below, "nouveau message", "nouveaux messages")
                ),
                Style::new().fg(theme::unread()),
            )
            .right_aligned(),
        );
    }
    let end = (scroll + height).min(t.lines.len());
    let visible = t.lines[scroll.min(end)..end].to_vec();
    app.geometry.links = link_spots(room, &visible, &t.kinds[scroll.min(end)..end], inner);
    frame.render_widget(block, timeline_area);
    if band_h > 0 {
        draw_room_band(frame, app, room, band);
    }
    frame.render_widget(Paragraph::new(visible), inner);

    // Avatars entièrement visibles seulement.
    for slot in &t.avatars {
        let (_, h) = slot.size.cells();
        if slot.line >= scroll && slot.line + usize::from(h) <= scroll + height {
            let y = inner.y + (slot.line - scroll) as u16;
            render_avatar(frame, app, &slot.key, slot.size, inner.x + slot.col, y);
        }
    }
    // Aperçus d'images entièrement visibles seulement (comme les avatars).
    app.geometry.images.clear();
    for slot in &t.images {
        if slot.line >= scroll && slot.line + usize::from(slot.height) <= scroll + height {
            let area = Rect::new(
                inner.x + slot.col,
                inner.y + (slot.line - scroll) as u16,
                slot.width,
                slot.height,
            )
            .intersection(inner);
            if !area.is_empty() {
                let place = (area.width, area.height);
                app.geometry.images.push((slot.path.clone(), place));
                // GIF en cours d'animation : son image du moment.
                let playing = app
                    .player
                    .as_ref()
                    .filter(|p| p.preview == slot.path && p.area == place)
                    .and_then(|p| p.frame.as_ref());
                match playing {
                    Some(image) => frame.render_widget(ratatui_image::Image::new(image), area),
                    None => app.avatars.render_preview(frame, &slot.path, area),
                }
            }
        }
    }

    // Champ de rédaction du salon, toujours visible en bas.
    let room_target = Target::Room(room_id.clone());
    let composing_room = app.composer.as_ref() == Some(&room_target);
    let draft = app.engine.draft(&room_target).to_owned();
    let composer_block = Block::bordered()
        .style(Style::new().bg(theme::composer_bg()))
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if composing_room {
            theme::accent()
        } else {
            theme::border()
        }))
        .title(Span::styled(
            match app
                .quoting
                .as_ref()
                .filter(|_| composing_room)
                .and_then(|id| room.find(id))
            {
                Some(quoted) => format!(
                    " Répondre à {} : « {} » ",
                    app.engine.display_name(&quoted.sender),
                    truncate(&crate::format::plain(&quoted.body), 40)
                ),
                None => format!(" Écrire dans « {} » ", room.name),
            },
            Style::new().fg(theme::dim()),
        ));
    let composer_inner = composer_block.inner(composer_area);
    let composer_line = if composing_room {
        Line::from(vec![
            Span::raw(draft),
            Span::styled("▏", Style::new().fg(theme::accent())),
        ])
    } else if !draft.is_empty() {
        Line::from(vec![
            Span::styled("brouillon : ", Style::new().fg(theme::draft())),
            Span::raw(truncate(
                &draft,
                usize::from(composer_inner.width).saturating_sub(30),
            )),
            Span::styled("  · i pour reprendre", Style::new().fg(theme::dim())),
        ])
    } else {
        Line::styled(
            "i pour écrire un message · r pour répondre dans un fil",
            Style::new().fg(theme::dim()),
        )
    };
    frame.render_widget(composer_block, composer_area);
    frame.render_widget(Paragraph::new(composer_line), composer_inner);

    // Raccourcis visibles à l'écran.
    let hints: &[(&str, &str)] = if app.composer.is_some() {
        &[
            ("Entrée", "envoyer"),
            ("Ctrl+R", "relire"),
            ("Ctrl+E", "réécrire"),
            ("Échap", "fermer, brouillon gardé"),
        ]
    } else if thread_tab {
        &[
            ("r", "répondre"),
            ("+", "réagir"),
            ("e", "modifier"),
            ("a", "joindre"),
            ("d", "ouvrir"),
            ("Suppr", "supprimer"),
            ("m", "fenêtre principale"),
            ("o", "salon en onglet"),
            ("ctrl+o", "sans basculer"),
            ("q", "fermer"),
        ]
    } else if pinned {
        &[
            ("↑↓", "message"),
            ("Entrée", "fil"),
            ("r", "répondre"),
            ("+", "réagir"),
            ("e", "modifier"),
            ("a", "joindre"),
            ("d", "ouvrir"),
            ("Suppr", "supprimer"),
            ("i", "écrire"),
            ("n", "fil non lu"),
            ("O", "fil en onglet"),
            ("ctrl", "sans basculer"),
            ("m", "fenêtre principale"),
            ("q", "fermer"),
        ]
    } else {
        match app.focus {
            Focus::Rooms => &[
                ("↑↓", "salon"),
                ("Entrée", "ouvrir"),
                ("o", "onglet Rex"),
                ("ctrl+o", "sans basculer"),
                ("/", "chercher"),
                ("e", "espace"),
                ("s", "tri"),
                ("S T", "style, thème"),
                ("?", "aide"),
                ("q", "quitter"),
            ],
            Focus::Timeline => &[
                ("↑↓", "message"),
                ("Entrée", "fil"),
                ("r", "répondre"),
                ("+", "réagir"),
                ("e", "modifier"),
                ("a", "joindre"),
                ("d", "ouvrir"),
                ("Suppr", "supprimer"),
                ("i", "écrire"),
                ("n", "fil non lu"),
                ("b", "retour"),
                ("o O", "onglet Rex"),
                ("ctrl", "sans basculer"),
                ("/", "chercher"),
                ("Tab", "salons"),
            ],
        }
    };
    let mut footer_spans = Vec::new();
    if !app.engine.notice().is_empty() {
        footer_spans.push(Span::styled(
            format!(" {}  ", app.engine.notice()),
            Style::new().fg(theme::unread()),
        ));
    } else if app.engine.encryption() == engine::Encryption::Unverified {
        footer_spans.push(Span::styled(
            " 🔒 Appareil non vérifié · V : vérifier (clé ou emoji)  ",
            Style::new().fg(theme::unread()),
        ));
    }
    if !app.status.is_empty() {
        footer_spans.push(Span::styled(
            format!(" {}  ", app.status),
            Style::new().fg(Color::Rgb(120, 210, 140)),
        ));
    }
    let hints: &[(&str, &str)] = if app.search.is_some() {
        &[
            ("frappe", "filtrer"),
            ("↑↓", "choisir"),
            ("Entrée", "ouvrir"),
            ("Échap", "annuler"),
        ]
    } else {
        hints
    };
    footer_spans.extend(key_hints(hints));
    if !app.live && app.composer.is_none() && app.search.is_none() {
        footer_spans.extend(key_hints(&[("F5 F6", "démo")]));
    }
    frame.render_widget(Paragraph::new(Line::from(footer_spans)), footer);

    // Mémorise la géométrie et la position (ancrée sur la ligne du haut).
    let anchor = t.kinds.get(scroll).map(|&kind| {
        let first = t.kinds.iter().position(|k| *k == kind).unwrap_or(scroll);
        (kind, scroll - first)
    });
    app.geometry.rooms_inner = rooms_inner;
    app.geometry.timeline_inner = inner;
    app.geometry.kinds = t.kinds;
    app.geometry.scroll = scroll;
    let ui = app.ui.entry(room_id).or_default();
    ui.scroll = scroll;
    ui.scroll_to = None;
    ui.anchor = anchor;
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use crate::app::{App, Backend};
    use crate::avatars::Avatars;

    fn screen(terminal: &Terminal<TestBackend>) -> String {
        let buffer = terminal.backend().buffer();
        let mut text = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                text.push_str(buffer[(x, y)].symbol());
            }
            text.push('\n');
        }
        text
    }

    #[test]
    fn la_colonne_des_conversations_suit_le_salon_choisi() {
        let host = link::Host::demo();
        let engine = host.engine.clone();
        let mut app = App::new(
            engine,
            Backend::Local(Box::new(host)),
            None,
            Avatars::default(),
        );
        // Assez haut pour un seul salon dans la colonne.
        let mut terminal = Terminal::new(TestBackend::new(100, 6)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        assert_eq!(app.geometry.rooms_scroll, 0);
        let text = screen(&terminal);
        assert!(text.contains("↓ 1"), "{text}");

        app.move_room(1);
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        assert_eq!(app.geometry.rooms_scroll, 1);
        let text = screen(&terminal);
        let second = app.engine.room(app.room_id()).unwrap().name.clone();
        assert!(text.contains(&second[..7]), "{text}");
        assert!(text.contains("↑ 1"));

        // Un clic sur la ligne visible choisit bien le salon affiché.
        let rooms = app.geometry.rooms_inner;
        app.click(rooms.x + 8, rooms.y);
        assert_eq!(app.current, 1);
    }
}

#[cfg(test)]
mod tests_rooms {
    use crate::app::{App, Backend};
    use crate::avatars::Avatars;

    fn app() -> App {
        let host = link::Host::demo();
        let engine = host.engine.clone();
        App::new(
            engine,
            Backend::Local(Box::new(host)),
            None,
            Avatars::default(),
        )
    }

    #[test]
    fn colonne_plus_haute_que_la_liste() {
        // Toutes les conversations tiennent : aucun repère, aucun débordement.
        let mut app = app();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 40)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        app.start_search();
        app.search_edit(|q| q.push_str("zzz"));
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
    }

    #[test]
    fn un_message_refuse_se_voit_et_s_abandonne() {
        for style in ["cartes", "bulles", "flux"] {
            let mut app = app();
            app.style = crate::app::TimelineStyle::from_id(style);
            let room = app.room_id().clone();
            let before = app.engine.room(&room).unwrap().main().len();
            let mut last = None;
            // Deux messages à la suite : le second est groupé sous le premier.
            for body in ["un", "deux"] {
                last = app
                    .engine
                    .submit(&engine::Command::Send {
                        target: engine::Target::Room(room.clone()),
                        body: body.into(),
                    })
                    .unwrap();
            }
            app.engine.mark_failed(&room, &last.unwrap());
            app.focus = crate::app::Focus::Timeline;
            app.select_edge(true);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
            terminal.draw(|f| super::draw(f, &mut app)).unwrap();
            let screen = terminal.backend().to_string();
            assert!(screen.contains("non envoyé · Entrée"), "{style}\n{screen}");
            assert!(app.selected_failed());
            app.engine
                .apply(&engine::Command::Discard {
                    room: room.clone(),
                    message: app
                        .engine
                        .room(&room)
                        .unwrap()
                        .main()
                        .last()
                        .unwrap()
                        .id
                        .clone(),
                })
                .unwrap();
            assert_eq!(app.engine.room(&room).unwrap().main().len(), before + 1);
        }
    }

    #[test]
    fn reagir_puis_retirer() {
        let mut app = app();
        app.start_react();
        assert!(app.reacting);
        app.react_with("👍");
        let room = app.engine.room(app.room_id()).unwrap();
        let message = &room.main()[app.room_ui().selected];
        assert_eq!(message.reactions[0].key, "👍");
        let local = message.reactions[0].by[0].1.clone();
        assert!(local.0.starts_with(engine::LOCAL_REACTION));

        let room_id = app.room_id().clone();
        // Une 2e fois : retirée.
        app.react_with("👍");
        let message = &app.engine.room(&room_id).unwrap().main()[app.room_ui().selected];
        assert!(message.reactions.is_empty());
    }

    #[test]
    fn naviguer_dans_un_fil_et_reagir_a_une_reponse() {
        let mut app = app();
        // Premier message de ce salon qui a un fil, déplié.
        let room = app.engine.room(app.room_id()).unwrap().clone();
        let i = (0..room.main().len())
            .find(|&i| !room.thread(&room.main()[i].id).is_empty())
            .unwrap();
        let root = room.main()[i].id.clone();
        app.move_selection(-100);
        app.move_selection(i as isize);
        assert_eq!(app.room_ui().selected, i);
        app.toggle_thread();
        app.move_selection(1);
        assert_eq!(app.selected_reply(), Some(0));
        let (target, on) = app.selected_target().unwrap();
        assert_eq!(on, Some(root.clone()));
        app.react_with("👀");
        let reply = app
            .engine
            .room(app.room_id())
            .unwrap()
            .find(&target)
            .unwrap()
            .clone();
        assert_eq!(reply.reactions[0].key, "👀");
        // Remonter : retour au message du fil.
        app.move_selection(-1);
        assert_eq!(app.selected_reply(), None);
        assert_eq!(app.room_ui().selected, i);
    }

    #[test]
    fn modifier_mon_message_et_supprimer_selon_les_droits() {
        let mut app = app();
        // Un de mes messages (la maquette en a un dans l'un des salons).
        let me = app.engine.me().clone();
        let (r, i) = (0..app.rooms.len())
            .find_map(|r| {
                let room = app.engine.room(&app.rooms[r])?;
                let i = room.main().iter().position(|m| m.sender == me)?;
                Some((r, i))
            })
            .expect("un message à moi dans la maquette");
        app.select_room(r);
        app.move_selection(-1000);
        app.move_selection(i as isize);
        let before = app.engine.room(app.room_id()).unwrap().main()[i]
            .body
            .clone();
        app.start_edit();
        if let Some(crate::app::Dialog::Edit { text, .. }) = &mut app.dialog {
            text.push_str(" (corrigé)");
        } else {
            panic!("pas de fenêtre de modification : {}", app.status);
        }
        app.dialog_submit();
        let room = app.engine.room(app.room_id()).unwrap();
        let mine = &room.main()[i];
        assert_eq!(mine.body, format!("{before} (corrigé)"));
        assert!(mine.edited);

        // Message d'un autre, sans droit de modération : refusé.
        let other = room.main().iter().position(|m| m.sender != me).unwrap();
        app.move_selection(-1000);
        app.move_selection(other as isize);
        app.start_delete();
        assert!(app.dialog.is_none());
        assert!(app.status.contains("modérateur"));
        // Avec le droit : confirmé, puis supprimé.
        let id = app.room_id().clone();
        app.engine.set_moderator(&id, true);
        app.start_delete();
        assert!(matches!(
            app.dialog,
            Some(crate::app::Dialog::Delete { .. })
        ));
        app.dialog_submit();
        let (target, _) = app.selected_target().unwrap();
        assert!(
            app.engine
                .room(&id)
                .unwrap()
                .find(&target)
                .unwrap()
                .redacted
        );
    }

    #[test]
    fn joindre_un_fichier_et_chemin_glisse() {
        use crate::app::clean_path;
        assert_eq!(clean_path("  "), None);
        assert_eq!(
            clean_path("/tmp/Mon\\ fichier\\ (2).png").as_deref(),
            Some("/tmp/Mon fichier (2).png")
        );
        assert_eq!(
            clean_path("'/tmp/a b.pdf'").as_deref(),
            Some("/tmp/a b.pdf")
        );

        let dir = std::env::temp_dir().join(format!("mx-joindre-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note de test.txt");
        std::fs::write(&file, b"bonjour").unwrap();

        let mut app = app();
        app.start_attach();
        if let Some(crate::app::Dialog::Attach { text, .. }) = &mut app.dialog {
            *text = file.to_string_lossy().replace(' ', "\\ ");
        }
        app.dialog_submit();
        let room = app.engine.room(app.room_id()).unwrap();
        let last = room.main().last().unwrap();
        let a = last.attachment.as_ref().expect("pièce jointe");
        assert_eq!(a.name, "note de test.txt");
        assert_eq!(a.size, Some(7));
        assert!(last.body.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn comparer_les_emoji_de_verification() {
        use engine::{Command, Verify};
        let mut app = app();
        app.command(Command::VerifyStart);
        assert_eq!(app.engine.verify(), Some(&Verify::Waiting));
        app.engine.set_verify(Some(Verify::Compare(vec![
            ("🐶".into(), "Chien".into()),
            ("🐷".into(), "Cochon".into()),
        ])));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("Cochon") && screen.contains("ils correspondent"));
        app.command(Command::VerifyAnswer { matches: true });
        assert_eq!(app.engine.verify(), Some(&Verify::Confirmed));
        app.command(Command::VerifyCancel);
        assert_eq!(app.engine.verify(), None);
    }

    #[test]
    fn message_mis_en_forme_dans_la_carte() {
        let mut app = app();
        let room = app.room_id().clone();
        let me = app.engine.me().clone();
        app.engine
            .receive(&room, me, "avant **Zorglub** après", None)
            .unwrap();
        app.sync_rooms();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 40)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let cells = buffer.content();
        let screen: String = cells.iter().map(|c| c.symbol()).collect();
        assert!(!screen.contains("**"), "les marqueurs ne s'affichent pas");
        // Dernière occurrence : la carte (la première est l'aperçu de la liste).
        let word: Vec<&str> = "Zorglub".split("").filter(|c| !c.is_empty()).collect();
        let index = (0..cells.len() - word.len())
            .rev()
            .find(|&i| (0..word.len()).all(|k| cells[i + k].symbol() == word[k]))
            .expect("texte affiché");
        assert!(
            cells[index]
                .style()
                .add_modifier
                .contains(ratatui::style::Modifier::BOLD)
        );
    }

    #[test]
    fn trois_styles_de_conversation() {
        use crate::app::TimelineStyle;
        let mut app = app();
        let room = app.room_id().clone();
        let me = app.engine.me().clone();
        app.engine.receive(&room, me, "Mabulle", None).unwrap();
        app.sync_rooms();
        let mut column = |style| {
            app.style = style;
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
            terminal.draw(|f| super::draw(f, &mut app)).unwrap();
            let buffer = terminal.backend().buffer().clone();
            let cells = buffer.content();
            let word = ["M", "a", "b", "u", "l", "l", "e"];
            let index = (0..cells.len() - word.len())
                .rev()
                .find(|&i| (0..word.len()).all(|k| cells[i + k].symbol() == word[k]))
                .expect("message affiché");
            let screen: String = cells.iter().map(|c| c.symbol()).collect();
            (index % usize::from(buffer.area.width), screen)
        };
        let (cards, screen) = column(TimelineStyle::Cards);
        assert!(screen.contains('▄'));
        let (bubbles, _) = column(TimelineStyle::Bubbles);
        let (flow, _) = column(TimelineStyle::Flow);
        // Ma bulle est poussée à droite ; cartes et flux restent à gauche.
        assert!(bubbles > cards + 20, "cartes {cards}, bulles {bubbles}");
        assert_eq!(flow, cards);
    }

    #[test]
    fn historique_plus_ancien_en_tete() {
        use engine::{EventId, Message};
        let mut app = app();
        let room_id = app.room_id().clone();
        let me = app.engine.me().clone();
        let old = |n: usize| Message {
            id: EventId(format!("$ancien{n}")),
            sender: me.clone(),
            body: format!("ancien {n}"),
            minute: 0,
            pending: false,
            failed: false,
            orphan_of: None,
            stamp: 1_000_000 + n as u64,
            edited: false,
            redacted: false,
            mention: false,
            reactions: Vec::new(),
            reply_to: None,
            attachment: None,
        };
        app.move_selection(1000);
        let selected = app.selected_id().unwrap();
        let unread_before = app.engine.room(&room_id).unwrap().unread_main();
        // Première adoption : le premier message est noté.
        app.command(engine::Command::MarkRead {
            target: engine::Target::Room(room_id.clone()),
            up_to: selected.clone(),
        });
        let unread = app.engine.room(&room_id).unwrap().unread_main();
        let added = app.engine.prepend_history(
            &room_id,
            vec![
                (old(1), None),
                (old(2), None),
                (old(3), Some(EventId("$ancien1".into()))),
            ],
            true,
        );
        assert_eq!(added, 3);
        app.follow_history();
        // La sélection suit le même message ; rien de nouveau n'est non lu.
        assert_eq!(app.selected_id(), Some(selected));
        let room = app.engine.room(&room_id).unwrap();
        assert_eq!(room.unread_main(), unread);
        assert!(unread <= unread_before);
        assert_eq!(room.main()[0].id.0, "$ancien1");
        assert_eq!(room.thread(&EventId("$ancien1".into())).len(), 1);
        assert!(room.history_complete);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 60)).unwrap();
        app.ui.get_mut(&room_id).unwrap().scroll = 0;
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
    }

    #[test]
    fn aide_et_touches_vim() {
        let mut app = app();
        app.help = true;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 60)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("Raccourcis") && screen.contains("gg G"));
    }

    #[test]
    fn repondre_en_citant() {
        let mut app = app();
        app.move_selection(-1000);
        let (quoted, _) = app.selected_target().unwrap();
        app.start_quote();
        assert_eq!(app.quoting, Some(quoted.clone()));
        app.composer_edit(|t| t.push_str("Bien reçu"));
        app.composer_send();
        assert_eq!(app.quoting, None);
        let room = app.engine.room(app.room_id()).unwrap();
        let sent = room.main().last().unwrap();
        assert_eq!(sent.reply_to, Some(quoted));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 50)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("↪"));
    }

    #[test]
    fn invitation_acceptee_ou_refusee() {
        let mut app = app();
        let id = engine::RoomId("!invite:fictif".into());
        app.engine.set_invite(&id, "Salon C", Some("Chloé"));
        app.sync_rooms();
        // Les invitations viennent en tête de la liste.
        assert_eq!(app.visible_rooms()[0].id, id);
        app.move_room(-100);
        assert_eq!(app.current_invite(), Some("Chloé"));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("t'invite"));
        app.answer_invite(true);
        assert_eq!(app.current_invite(), None);
        app.engine.set_invite(&id, "Salon C", Some("Chloé"));
        app.sync_rooms();
        app.move_room(-100);
        app.answer_invite(false);
        assert!(app.engine.room(&id).is_none());
    }

    #[test]
    fn reagir_avec_un_emoji_tape() {
        let mut app = app();
        app.start_react();
        app.reaction_text.push('🦀');
        let text = app.reaction_text.clone();
        app.react_with(&text);
        let room = app.engine.room(app.room_id()).unwrap();
        let message = &room.main()[app.room_ui().selected];
        assert!(message.reactions.iter().any(|r| r.key == "🦀"));
    }

    #[test]
    fn couper_les_alertes_du_salon() {
        let mut app = app();
        let room = app.room_id().clone();
        app.toggle_mute();
        assert!(app.engine.room(&room).unwrap().muted);
        assert!(app.visible_rooms().iter().any(|r| r.id == room && r.muted));
        app.toggle_mute();
        assert!(!app.engine.room(&room).unwrap().muted);
    }

    #[test]
    fn chercher_dans_les_messages() {
        let mut app = app();
        app.focus = crate::app::Focus::Timeline;
        app.start_find();
        let body = app.engine.room(app.room_id()).unwrap().main()[0]
            .body
            .clone();
        let word: String = body.split_whitespace().next().unwrap().to_uppercase();
        app.find_edit(|q| q.push_str(&word));
        let matches = app.find_matches();
        assert!(!matches.is_empty());
        assert!(matches.iter().any(|(i, r)| *i == 0 && r.is_none()));
        // On revient au plus récent après un tour complet.
        let first = app.room_ui().selected;
        for _ in 0..matches.len() {
            app.find_move(1);
        }
        assert_eq!(app.room_ui().selected, first);
        app.find_edit(|q| q.push_str("zzzintrouvable"));
        assert!(app.find_matches().is_empty());
    }

    fn screen(app: &mut App) -> String {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 60)).unwrap();
        terminal.draw(|f| super::draw(f, app)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn un_long_fil_s_ouvre_sur_la_fin_et_se_remonte() {
        let mut app = app();
        let room = app.room_id().clone();
        let (me, alice) = (
            app.engine.me().clone(),
            engine::UserId("@alice:fictif".into()),
        );
        let root = app
            .engine
            .receive(&room, me, "Question longue", None)
            .unwrap();
        for n in 0..45 {
            app.engine
                .receive(
                    &room,
                    alice.clone(),
                    &format!("réponse n{n:02}"),
                    Some(&root),
                )
                .unwrap();
        }
        let last = app.engine.room(&room).unwrap().thread(&root)[44].id.clone();
        app.engine
            .mark_read(&engine::Target::Thread(room.clone(), root.clone()), &last)
            .unwrap();
        app.focus = crate::app::Focus::Timeline;
        app.select_edge(true);
        app.set_thread_open(true);
        let start = |app: &App| {
            app.room_ui()
                .thread_start(app.engine.room(&room).unwrap(), &root)
        };
        let shown = screen(&mut app);
        assert!(
            shown.contains("voir les 35 réponses précédentes"),
            "{shown}"
        );
        assert!(shown.contains("n44") && !shown.contains("n34"), "{shown}");
        // Une nouvelle réponse s'ajoute sans décaler le début.
        app.engine
            .receive(&room, alice.clone(), "réponse n45", Some(&root))
            .unwrap();
        screen(&mut app);
        assert_eq!(start(&app), 35);
        // ↓ entre dans le fil à la première réponse montrée ; ↑ la dépasse et
        // montre les précédentes.
        app.room_ui_mut().reply = None;
        app.move_selection(1);
        assert_eq!(app.selected_reply(), Some(35));
        app.move_selection(-1);
        screen(&mut app);
        assert_eq!((app.selected_reply(), start(&app)), (Some(34), 15));
        let i = app.room_ui().selected;
        app.show_earlier(i, true);
        screen(&mut app);
        assert_eq!(start(&app), 0);
        // Tout replier oublie la place ; tout déplier repart de la fin.
        app.set_all_threads_open(false);
        screen(&mut app);
        app.set_all_threads_open(true);
        screen(&mut app);
        assert!(start(&app) > 30);
    }

    #[test]
    fn un_gif_ne_s_anime_que_selectionne_visible_et_fenetre_active() {
        use crate::app::Focus;
        let file = crate::gif::tests::sample("vue", 3);
        let mut picker = ratatui_image::picker::Picker::halfblocks();
        picker.set_protocol_type(ratatui_image::picker::ProtocolType::Kitty);
        let mut app = app();
        app.avatars = crate::avatars::Avatars::load(&picker);
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        app.gif_sink = Some(std::sync::Arc::new(move |f| {
            tx.lock().unwrap().send(f).is_ok()
        }));
        let room = app.room_id().clone();
        let target = engine::Target::Room(room.clone());
        app.engine
            .send_file(&target, &file.to_string_lossy())
            .unwrap();
        app.select_edge(true);
        // Liste des salons active : rien.
        app.focus = Focus::Rooms;
        screen(&mut app);
        assert!(!app.animate() && app.player.is_none());
        app.focus = Focus::Timeline;
        screen(&mut app);
        app.animate();
        let first = app.player.as_ref().expect("animation lancée").id;
        let frame = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        app.gif_frame(frame);
        assert!(app.player.as_ref().unwrap().frame.is_some());
        screen(&mut app);
        assert!(!app.animate());
        assert_eq!(app.player.as_ref().unwrap().id, first, "même animation");
        // Fenêtre quittée : image fixe, à redessiner ; retour : elle repart.
        app.active = false;
        assert!(app.animate() && app.player.is_none());
        app.active = true;
        app.animate();
        assert_ne!(app.player.as_ref().unwrap().id, first);
        // Autre message choisi : arrêt.
        app.move_selection(-1);
        screen(&mut app);
        app.animate();
        assert!(app.player.is_none());
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn qui_ecrit_dans_la_liste_et_sous_la_conversation() {
        let user = |name: &str| engine::UserId(format!("@{name}:fictif"));
        let mut app = app();
        let a = engine::RoomId("!salon-a:fictif".into());
        let index = app.rooms.iter().position(|r| *r == a).unwrap();
        app.select_room(index);
        let me = app.engine.me().clone();
        app.engine.set_typing(&a, vec![user("alice"), me]);
        let shown = screen(&mut app);
        assert!(shown.contains("✎ Alice Martin écrit…"), "{shown}");
        // Prénom seul dans la liste des salons.
        assert!(shown.contains(" Alice écrit…"), "{shown}");
        let both = vec![user("alice"), user("bob")];
        app.engine.set_typing(&a, both);
        assert!(screen(&mut app).contains("Alice Martin et Bob Durand écrivent…"));
        // Fenêtre étroite : prénom entier plutôt que nom coupé.
        app.engine.set_typing(&a, vec![user("chloe")]);
        let mut narrow =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        narrow.draw(|f| super::draw(f, &mut app)).unwrap();
        let shown = narrow.backend().to_string();
        assert!(
            shown.contains("✎ Chloé écrit…") || shown.contains("✎ Chloé Petit écrit…"),
            "{shown}"
        );
        // Son message arrive : elle n'écrit plus.
        app.engine.receive(&a, user("bob"), "voilà", None).unwrap();
        app.engine.set_typing(&a, vec![]);
        assert!(!screen(&mut app).contains("✎"));
    }

    #[test]
    fn sujet_et_droits_des_membres() {
        use crate::app::Dialog;
        let mut app = app();
        let a = engine::RoomId("!salon-a:fictif".into());
        let index = app.rooms.iter().position(|r| *r == a).unwrap();
        app.select_room(index);
        app.start_topic();
        let Some(Dialog::Topic { text }) = &mut app.dialog else {
            panic!("fenêtre du sujet attendue");
        };
        *text = "Nouveau sujet".into();
        assert!(screen(&mut app).contains("Sujet du salon"));
        app.dialog_submit();
        assert_eq!(app.engine.room(&a).unwrap().topic, "Nouveau sujet");

        let bob = engine::UserId("@bob:fictif".into());
        app.start_members();
        let pick = app.room_members().iter().position(|u| *u == bob).unwrap();
        app.members = Some(pick);
        assert!(screen(&mut app).contains("modérateur"));
        app.members_level(100);
        assert!(screen(&mut app).contains("Tu ne pourras plus lui retirer ces droits"));
        app.dialog_submit();
        assert_eq!(app.engine.room(&a).unwrap().level(&bob), 100);
        // Administrateur comme moi : je ne peux plus le rétrograder.
        app.start_members();
        app.members = Some(pick);
        app.members_level(0);
        assert!(app.dialog.is_none());
        assert!(app.status.contains("pas les droits"));
        // Salon où je n'ai aucun droit.
        app.members = None;
        app.select_room(1 - index.min(1));
        app.start_topic();
        assert!(app.dialog.is_none());
    }

    #[test]
    fn membres_et_message_direct() {
        let mut app = app();
        app.start_members();
        let members = app.room_members();
        assert!(members.len() >= 2);
        // Moi en dernier : la première personne est quelqu'un d'autre.
        assert_ne!(&members[0], app.engine.me());
        let other = members[0].clone();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        app.members_open();
        let room = app.engine.direct_room(&other).cloned().unwrap();
        assert_eq!(app.room_id(), &room);
        // Une deuxième demande rouvre le même salon.
        let count = app.engine.rooms().len();
        app.start_members();
        app.members = Some(0);
        assert!(app.room_members().contains(&other));
        app.pending_direct = Some(other.clone());
        app.command(engine::Command::OpenDirect { user: other });
        assert_eq!(app.engine.rooms().len(), count);
    }

    #[test]
    fn colonne_filtree_par_espace_surligne_et_clique_le_bon_salon() {
        let mut app = app();
        // Un espace qui ne contient que le deuxième salon de la liste.
        let second = app.rooms[1].clone();
        let mut engine = app.engine.clone();
        engine.upsert_space(
            engine::RoomId("!espace:fictif".into()),
            "Espace",
            vec![second.clone()],
        );
        app.engine = engine;
        app.next_space();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        // Un clic sur la seule ligne affichée choisit ce salon, surligné en tête.
        let rooms = app.geometry.rooms_inner;
        app.click(rooms.x + 8, rooms.y);
        assert_eq!(*app.room_id(), second);
        assert_eq!(app.highlighted_room(), Some(0));
        // ↑↓ restent dans la colonne affichée.
        app.move_room(1);
        assert_eq!(*app.room_id(), second);
        app.move_room(-1);
        assert_eq!(*app.room_id(), second);
    }

    #[test]
    fn appel_en_cours_affiche_et_rejoint() {
        use crate::app::MenuAction;
        let mut app = app();
        let a = engine::RoomId(engine::demo::SALON_A.into());
        let index = app.rooms.iter().position(|r| *r == a).unwrap();
        app.select_room(index);
        assert!(
            app.visible_rooms()
                .iter()
                .any(|r| r.id == a && r.in_call == 2)
        );
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("Appel en cours"));
        assert!(screen.contains("Alice, Chloé"));
        // Sans application d'appel réglée : rien n'est ouvert, on explique.
        app.join_call();
        assert!(app.status.contains("Aucune application d'appel"));
        // Le clic droit sur le salon propose de rejoindre l'appel.
        let rooms = app.geometry.rooms_inner;
        let rank = app.highlighted_room().unwrap() as u16;
        app.right_click(rooms.x + 8, rooms.y + rank * 3);
        let menu = app.menu.clone().unwrap();
        assert!(menu.items.iter().any(|(_, a)| *a == MenuAction::JoinCall));
        // Un salon sans appel ne le propose pas.
        let b = engine::RoomId(engine::demo::SALON_B.into());
        let index = app.rooms.iter().position(|r| *r == b).unwrap();
        app.select_room(index);
        app.join_call();
        assert!(app.status.contains("Pas d'appel"));
    }

    #[test]
    fn liens_cliquables_dans_la_conversation() {
        let mut app = app();
        app.start_room_message();
        app.composer_edit(|t| {
            t.push_str("le compte rendu est ici https://exemple.org/compte-rendu merci")
        });
        app.composer_send();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        let spot = app.geometry.links.first().cloned().expect("lien repéré");
        assert_eq!(spot.url, "https://exemple.org/compte-rendu");
        // Le texte à cet endroit de l'écran est bien le lien.
        let buffer = terminal.backend().buffer();
        let shown: String = (spot.x..spot.x + spot.width)
            .map(|x| buffer[(x, spot.row)].symbol().to_owned())
            .collect();
        assert!(spot.url.contains(&shown) && shown.starts_with("https://"));
        assert_eq!(
            app.link_at(spot.x, spot.row).as_deref(),
            Some(spot.url.as_str())
        );
        assert_eq!(app.link_at(spot.x + spot.width, spot.row), None);
    }

    #[test]
    fn relire_et_reecrire_sans_rien_ecraser() {
        use crate::app::Assist;
        use std::sync::{Arc, Mutex};
        let mut app = app();
        let sent: Arc<Mutex<Vec<(polish::Kind, String)>>> = Arc::default();
        let log = sent.clone();
        app.assist_spawn = Some(Box::new(move |kind, draft| {
            log.lock().unwrap().push((kind, draft));
        }));
        app.start_room_message();
        let target = app.composer.clone().unwrap();
        // Brouillon vide : rien n'est demandé.
        app.start_assist(polish::Kind::Proofread);
        assert!(app.assist.is_none() && sent.lock().unwrap().is_empty());

        app.composer_edit(|t| t.push_str("la reunion et décaler"));
        app.start_assist(polish::Kind::Proofread);
        assert_eq!(sent.lock().unwrap()[0].1, "la reunion et décaler");
        assert!(matches!(app.assist, Some(Assist::Working { .. })));
        app.assist_done(Ok("La réunion est décalée.".into()));
        assert!(matches!(app.assist, Some(Assist::Proposal { .. })));
        // Proposition affichée ; Échap la refuse, le brouillon reste le mien.
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        app.assist_cancel();
        assert_eq!(app.engine.draft(&target), "la reunion et décaler");

        // Entrée applique, sans rien envoyer.
        app.start_assist(polish::Kind::Rewrite);
        app.assist_done(Ok("La réunion est décalée.".into()));
        let before = app.engine.room(app.room_id()).unwrap().main().len();
        app.assist_apply();
        assert_eq!(app.engine.draft(&target), "La réunion est décalée.");
        assert_eq!(app.engine.room(app.room_id()).unwrap().main().len(), before);

        // Brouillon modifié pendant le traitement : la réponse est ignorée.
        app.start_assist(polish::Kind::Proofread);
        app.composer_edit(|t| t.push_str(" !"));
        app.assist_done(Ok("Autre chose.".into()));
        assert!(app.assist.is_none());
        assert_eq!(app.engine.draft(&target), "La réunion est décalée. !");
        assert!(app.status.contains("a changé"));

        // Erreur du modèle : expliquée, brouillon intact.
        app.start_assist(polish::Kind::Rewrite);
        app.assist_done(Err("Apple Intelligence n'est pas activé".into()));
        assert!(app.assist.is_none());
        assert!(app.status.contains("n'est pas activé"));
        assert_eq!(app.engine.draft(&target), "La réunion est décalée. !");
    }

    #[test]
    fn menus_contextuels_au_clic_droit() {
        use crate::app::{LineKind, MenuAction};
        let mut app = app();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        // Clic droit sur l'en-tête d'un message visible.
        let g = &app.geometry;
        let line = (g.scroll..g.kinds.len())
            .take(usize::from(g.timeline_inner.height))
            .find(|&l| matches!(g.kinds[l], LineKind::Header(_)))
            .unwrap();
        let row = g.timeline_inner.y + (line - g.scroll) as u16;
        let column = g.timeline_inner.x + 10;
        app.right_click(column, row);
        let menu = app.menu.clone().unwrap();
        let actions: Vec<MenuAction> = menu.items.iter().map(|(_, a)| *a).collect();
        assert!(actions.contains(&MenuAction::ReplyThread));
        assert!(actions.contains(&MenuAction::React));
        terminal.draw(|f| super::draw(f, &mut app)).unwrap();
        // Le menu se dessine, et un clic sur « Réagir… » ouvre le choix.
        let area = menu.area(app.geometry.screen);
        let react = actions
            .iter()
            .position(|a| *a == MenuAction::React)
            .unwrap();
        let item = menu.item_at(app.geometry.screen, area.x + 2, area.y + 1 + react as u16);
        assert_eq!(item, Some(react));
        app.menu_run(item);
        assert!(app.reacting && app.menu.is_none());
        app.reacting = false;

        // Clic droit sur un salon : couper ses alertes.
        let rooms = app.geometry.rooms_inner;
        app.right_click(rooms.x + 3, rooms.y);
        let menu = app.menu.clone().unwrap();
        let mute = menu
            .items
            .iter()
            .position(|(_, a)| *a == MenuAction::Mute)
            .unwrap();
        app.menu_run(Some(mute));
        assert!(app.engine.room(app.room_id()).unwrap().muted);
        // Un clic droit dans le vide n'ouvre rien.
        app.right_click(0, 0);
        assert!(app.menu.is_none());
    }

    #[test]
    fn recherche_puis_ouverture() {
        let mut app = app();
        app.start_search();
        // Sans accent ni majuscule : « exploitation » trouve « Salon B · exploitation ».
        app.search_edit(|q| q.push_str("EXPLOI"));
        let found: Vec<_> = app.visible_rooms().into_iter().map(|r| r.name).collect();
        assert_eq!(found.len(), 1, "{found:?}");
        app.search_open();
        assert!(app.search.is_none());
        assert_eq!(app.engine.room(app.room_id()).unwrap().name, found[0]);
    }

    #[test]
    fn ordre_alphabetique_et_activite() {
        let mut app = app();
        app.room_order = config::RoomOrder::Alphabetical;
        app.sync_rooms();
        let names: Vec<_> = app.room_summaries().into_iter().map(|r| r.name).collect();
        let mut sorted = names.clone();
        sorted.sort_by_key(|n| n.to_lowercase());
        assert_eq!(names, sorted);
        // Un message dans le dernier salon le fait passer en tête par activité.
        app.room_order = config::RoomOrder::Activity;
        app.sync_rooms();
        let last = app.rooms.last().unwrap().clone();
        app.select_room(app.rooms.len() - 1);
        app.start_room_message();
        app.composer_edit(|t| t.push_str("coucou"));
        app.composer_send();
        assert_eq!(app.rooms[0], last);
        assert_eq!(app.room_id(), &last);
    }
}
