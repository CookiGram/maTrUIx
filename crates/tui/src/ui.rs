//! Rendu. N'écrit rien de plus que l'état : ni horloge ni animation, pour que
//! Rex ne signale du contenu « non vu » que lorsqu'il y a vraiment du nouveau.

use engine::{Message, Room, Target, UserId};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::app::{App, Focus, LineKind, RoomUi};

const PALETTE: [Color; 6] = [
    Color::Rgb(64, 120, 200),
    Color::Rgb(200, 90, 70),
    Color::Rgb(70, 160, 100),
    Color::Rgb(170, 100, 190),
    Color::Rgb(210, 150, 40),
    Color::Rgb(60, 160, 170),
];

fn color_of(user: &UserId) -> Color {
    let hash = user
        .0
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    PALETTE[hash as usize % PALETTE.len()]
}

fn initials(name: &str) -> String {
    let mut letters = name.split_whitespace().filter_map(|w| w.chars().next());
    let first = letters.next().unwrap_or('?');
    let second = letters.next().unwrap_or(' ');
    format!("{first}{second}").to_uppercase()
}

/// Coupe le texte en lignes d'au plus `width` caractères, aux espaces si possible.
fn wrap(text: &str, width: usize) -> Vec<String> {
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

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}

struct Timeline {
    lines: Vec<Line<'static>>,
    kinds: Vec<LineKind>,
    header_line: Vec<usize>,
    /// Dernière ligne à garder visible quand le message est sélectionné (sans les réponses).
    block_end: Vec<usize>,
    composer_line: Option<usize>,
}

impl Timeline {
    fn push(&mut self, kind: LineKind, line: Line<'static>) {
        self.lines.push(line);
        self.kinds.push(kind);
    }
}

fn author_line(
    app: &App,
    message: &Message,
    prefix: Vec<Span<'static>>,
    unread: bool,
) -> Line<'static> {
    let name = app.engine.display_name(&message.sender).to_owned();
    let color = color_of(&message.sender);
    let mut spans = prefix;
    spans.push(Span::styled(
        format!(" {} ", initials(&name)),
        Style::new()
            .bg(color)
            .fg(Color::Black)
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::raw(" "));
    spans.push(Span::styled(
        name,
        Style::new().fg(color).add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::styled(
        format!("  {}", message.time_label()),
        Style::new().fg(Color::DarkGray),
    ));
    if unread {
        spans.push(Span::styled("  ● nouveau", Style::new().fg(Color::Yellow)));
    }
    Line::from(spans)
}

fn composer_spans(text: &str) -> Vec<Span<'static>> {
    vec![
        Span::styled("✎ ", Style::new().fg(Color::Cyan)),
        Span::raw(text.to_owned()),
        Span::styled("▏", Style::new().fg(Color::Cyan)),
    ]
}

fn build(app: &App, room: &Room, ui: &RoomUi, width: usize) -> Timeline {
    let mut t = Timeline {
        lines: Vec::new(),
        kinds: Vec::new(),
        header_line: Vec::new(),
        block_end: Vec::new(),
        composer_line: None,
    };
    let body_width = width.saturating_sub(6);
    let dim = Style::new().fg(Color::DarkGray);

    for (i, message) in room.main().iter().enumerate() {
        let selected = i == ui.selected;
        let marker = if selected && app.focus == Focus::Timeline {
            Span::styled("▌", Style::new().fg(Color::Cyan))
        } else if selected {
            Span::styled("▌", dim)
        } else {
            Span::raw(" ")
        };
        t.header_line.push(t.lines.len());
        t.push(
            LineKind::Header(i),
            author_line(
                app,
                message,
                vec![marker.clone()],
                !room.is_main_read(i) || ui.fresh.contains(&message.id),
            ),
        );
        for chunk in wrap(&message.body, body_width) {
            t.push(
                LineKind::Body(i),
                Line::from(vec![marker.clone(), Span::raw(format!("     {chunk}"))]),
            );
        }

        let replies = room.thread(&message.id);
        let thread_target = Target::Thread(room.id.clone(), message.id.clone());
        let composing = app.composer.as_ref() == Some(&thread_target);
        let draft = app.engine.draft(&thread_target);
        if !replies.is_empty() || composing {
            let unread = room.unread_in_thread(&message.id);
            let expanded = ui.expanded.contains(&message.id) || composing;
            let mut summary = vec![
                marker.clone(),
                Span::styled(
                    format!("     ↳ {}", plural(replies.len(), "réponse", "réponses")),
                    Style::new().fg(Color::Cyan),
                ),
            ];
            if unread > 0 {
                summary.push(Span::styled(
                    format!(" · {}", plural(unread, "nouvelle", "nouvelles")),
                    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                ));
            }
            if !draft.is_empty() && !composing {
                summary.push(Span::styled(
                    " · brouillon",
                    Style::new().fg(Color::Magenta),
                ));
            }
            if selected {
                let hint = if expanded {
                    "  (Entrée replier · r répondre)"
                } else {
                    "  (Entrée déplier · r répondre)"
                };
                summary.push(Span::styled(hint, dim));
            }
            t.push(LineKind::Summary(i), Line::from(summary));
            t.block_end.push(t.lines.len() - 1);

            if expanded {
                for (r, reply) in replies.iter().enumerate() {
                    let unread =
                        !room.is_reply_read(&message.id, r) || ui.fresh.contains(&reply.id);
                    let bar = Span::styled("     │ ", Style::new().fg(Color::Cyan));
                    t.push(
                        LineKind::Reply(i, r),
                        author_line(app, reply, vec![Span::raw(" "), bar.clone()], unread),
                    );
                    for chunk in wrap(&reply.body, width.saturating_sub(13)) {
                        t.push(
                            LineKind::ReplyBody(i, r),
                            Line::from(vec![
                                Span::raw(" "),
                                bar.clone(),
                                Span::raw(format!("     {chunk}")),
                            ]),
                        );
                    }
                }
                if composing {
                    let mut spans = vec![
                        Span::raw(" "),
                        Span::styled("     │ ", Style::new().fg(Color::Cyan)),
                    ];
                    spans.extend(composer_spans(draft));
                    t.composer_line = Some(t.lines.len());
                    t.push(LineKind::Composer, Line::from(spans));
                }
            } else if let Some(last) = replies.last() {
                let name = app.engine.display_name(&last.sender).to_owned();
                let preview = truncate(
                    &format!("{name} : {}", last.body),
                    body_width.saturating_sub(4),
                );
                t.push(
                    LineKind::Preview(i),
                    Line::from(vec![
                        Span::raw(" "),
                        Span::styled(format!("       {preview}"), dim),
                    ]),
                );
            }
        } else {
            t.block_end.push(t.lines.len() - 1);
        }
        t.push(LineKind::Blank(i), Line::raw(""));
    }

    let room_target = Target::Room(room.id.clone());
    let draft = app.engine.draft(&room_target);
    if app.composer.as_ref() == Some(&room_target) {
        t.composer_line = Some(t.lines.len());
        t.push(LineKind::Composer, Line::from(composer_spans(draft)));
    } else if !draft.is_empty() {
        t.push(
            LineKind::Draft,
            Line::from(Span::styled(
                format!("✎ brouillon : {}", truncate(draft, body_width)),
                Style::new().fg(Color::Magenta),
            )),
        );
    }
    t
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [main, footer] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(frame.area());
    let [left, right] =
        Layout::horizontal([Constraint::Length(34), Constraint::Min(30)]).areas(main);
    let focus_style = |focused: bool| {
        if focused {
            Style::new().fg(Color::Cyan)
        } else {
            Style::new().fg(Color::DarkGray)
        }
    };

    // Liste des conversations.
    let rooms_block = Block::bordered()
        .title(" Conversations ")
        .border_style(focus_style(app.focus == Focus::Rooms));
    let rooms_inner = rooms_block.inner(left);
    let room_lines: Vec<Line> = app
        .engine
        .rooms()
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            let unread = r.unread_main > 0 || r.unread_threads > 0;
            let mut style = Style::new();
            if unread {
                style = style.add_modifier(Modifier::BOLD);
            }
            if i == app.current {
                style = style.bg(Color::Rgb(40, 50, 70));
            }
            let mut spans = vec![Span::styled(truncate(&r.name, 22), style)];
            if r.unread_main > 0 {
                spans.push(Span::styled(
                    format!(" {}", r.unread_main),
                    Style::new().fg(Color::Yellow),
                ));
            }
            if r.unread_threads > 0 {
                spans.push(Span::styled(
                    format!(" ↳{}", r.unread_threads),
                    Style::new().fg(Color::Cyan),
                ));
            }
            Line::from(spans)
        })
        .collect();
    frame.render_widget(rooms_block, left);
    frame.render_widget(Paragraph::new(room_lines), rooms_inner);

    // Conversation affichée.
    let room_id = app.room_id().clone();
    let room = app.engine.room(&room_id).expect("salon connu");
    let ui = app.room_ui();
    let block = Block::bordered()
        .title(format!(" {} ", room.name))
        .border_style(focus_style(app.focus == Focus::Timeline));
    let inner = block.inner(right);
    let height = usize::from(inner.height);
    let t = build(app, room, ui, usize::from(inner.width));

    let mut scroll = ui.scroll;
    if let Some((kind, delta)) = ui.anchor
        && let Some(p) = t.kinds.iter().position(|k| *k == kind)
    {
        scroll = p + delta;
    }
    if let Some(i) = ui.scroll_to.filter(|&i| i < t.header_line.len()) {
        scroll = t.header_line[i];
    } else if ui.follow && !t.header_line.is_empty() {
        let sel = ui.selected.min(t.header_line.len() - 1);
        let (top, bottom) = match t.composer_line {
            Some(c) => (c, c),
            None => (t.header_line[sel], t.block_end[sel]),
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
                    " ↑ {} plus haut (n) ",
                    plural(threads_above, "fil actif", "fils actifs")
                ),
                Style::new().fg(Color::Yellow),
            )
            .right_aligned(),
        );
    }
    if new_below > 0 {
        block = block.title_bottom(
            Line::styled(
                format!(
                    " {} ↓ ",
                    plural(new_below, "nouveau message", "nouveaux messages")
                ),
                Style::new().fg(Color::Yellow),
            )
            .right_aligned(),
        );
    }

    let end = (scroll + height).min(t.lines.len());
    let visible = t.lines[scroll.min(end)..end].to_vec();
    frame.render_widget(block, right);
    frame.render_widget(Paragraph::new(visible), inner);

    // Pied de page : raccourcis visibles à l'écran.
    let help = if app.composer.is_some() {
        "Entrée envoyer · Échap fermer (brouillon gardé)"
    } else {
        match app.focus {
            Focus::Rooms => {
                "↑↓ salon · Tab/Entrée conversation · o onglet Rex · q quitter · F5/F6 démo"
            }
            Focus::Timeline => {
                "↑↓ message · Entrée déplier · r répondre · i écrire · n fil non lu · b retour · o/O onglet Rex · Tab · q · F5/F6 démo"
            }
        }
    };
    let footer_line = if app.status.is_empty() {
        Line::styled(help, Style::new().fg(Color::DarkGray))
    } else {
        Line::from(vec![
            Span::styled(app.status.clone(), Style::new().fg(Color::Green)),
            Span::styled(format!("  ·  {help}"), Style::new().fg(Color::DarkGray)),
        ])
    };
    frame.render_widget(Paragraph::new(footer_line), footer);

    // Mémorise la géométrie et la position (ancrée sur la ligne du haut).
    let anchor = t.kinds.get(scroll).map(|&kind| {
        let first = t.kinds.iter().position(|k| *k == kind).unwrap_or(scroll);
        (kind, scroll - first)
    });
    app.geometry.rooms_inner = rooms_inner;
    app.geometry.timeline_inner = inner;
    app.geometry.kinds = t.kinds;
    app.geometry.scroll = scroll;
    let ui = app
        .ui
        .get_mut(&room_id)
        .expect("état de vue créé à l'ouverture du salon");
    ui.scroll = scroll;
    ui.scroll_to = None;
    ui.anchor = anchor;
}
