//! Mise en lignes de la conversation, dans l'un des trois styles :
//! - « cartes » (par défaut) : chaque message dans une carte à fond plein,
//!   avatar à gauche, nom et heure dans la carte ;
//! - « bulles » : bulles à la largeur du texte, les miennes à droite ;
//! - « flux aéré » : sans cadre, fond teinté seulement pour la sélection.
//!
//! Dans les trois, les fils restent sous leur message, sur un rail coloré.

use engine::{Message, Room, Target};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::app::{App, Focus, LineKind, RoomUi, TimelineStyle};
use crate::avatars::{AvatarSize, user_key};
use crate::format;
use crate::ui::{
    Timeline, attachment_label, color_of, plural, preview_cells, separator, theme, truncate, wrap,
};

/// Colonnes avant la carte : marqueur de sélection, avatar (4), espace.
const CARD_X: usize = 6;
/// Colonnes avant le contenu d'un fil : retrait + rail.
const RAIL_X: usize = 7;
/// Largeur maximale d'une carte, en colonnes.
const MAX_CARD: usize = 90;

pub fn build(app: &App, room: &Room, ui: &RoomUi, width: usize) -> Timeline {
    let mut t = Timeline::default();
    // Largeur plafonnée : au-delà, les lignes deviennent difficiles à lire.
    let card_max = width.saturating_sub(CARD_X + 1).clamp(12, MAX_CARD);
    let text_max = card_max - 3;
    // Les séparateurs s'alignent sur la largeur des cartes.
    let band = (CARD_X + card_max).min(width);
    let main = room.main();
    let only = app.pinned_thread();
    let first_unread = (0..main.len())
        .find(|&i| !room.is_main_read(i) || ui.fresh.contains(&main[i].id))
        .filter(|_| only.is_none());

    // Haut de la conversation : début, ou plus ancien à charger en remontant.
    if only.is_none() && !main.is_empty() {
        let top = if room.history_complete {
            "Début de la conversation"
        } else {
            "↑ remonte pour charger les messages plus anciens"
        };
        t.push(LineKind::Top, separator(top, band, theme::border()));
    }
    let today = crate::dates::day_of(crate::dates::now());
    let mut last_day = None;

    for (i, message) in main.iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let selected = i == ui.selected;
        let focused = selected && app.focus == Focus::Timeline;
        let is_new = !room.is_main_read(i) || ui.fresh.contains(&message.id);
        // Jour du message, quand il change.
        let day = crate::dates::day_of(message.stamp);
        if only.is_none() && last_day != Some(day) {
            if last_day.is_some() {
                t.push(LineKind::Blank(i), Line::raw(""));
            }
            t.push(
                LineKind::Day(i),
                separator(&crate::dates::label(day, today), band, theme::dim()),
            );
            last_day = Some(day);
        } else if only.is_some() && last_day.is_none() {
            t.push(
                LineKind::Day(i),
                separator(&crate::dates::label(day, today), band, theme::dim()),
            );
            last_day = Some(day);
        }
        if Some(i) == first_unread {
            // Une ligne d'air avant le séparateur, après la carte ou le fil précédent.
            if i > 0 {
                t.push(LineKind::Blank(i), Line::raw(""));
            }
            t.push(
                LineKind::Separator(i + 1),
                separator("nouveaux", band, theme::unread()),
            );
        }
        let previous = i.checked_sub(1).map(|p| &main[p]);
        // Un message refusé garde son en-tête : c'est là que l'échec s'affiche.
        let continuation = Some(i) != first_unread
            && !message.failed
            && message.orphan_of.is_none()
            && previous.is_some_and(|p| {
                p.sender == message.sender
                    && message.minute.saturating_sub(p.minute) <= 5
                    && room.thread(&p.id).is_empty()
            });

        let marker = if focused {
            Span::styled("▌", Style::new().fg(theme::accent()))
        } else if selected {
            Span::styled("▌", Style::new().fg(theme::border()))
        } else {
            Span::raw(" ")
        };

        if !continuation && i > 0 && Some(i) != first_unread {
            t.push(LineKind::Blank(i), Line::raw(""));
        }
        t.header_line.push(t.lines.len());

        // La carte : fond plein, bords adoucis par des demi-blocs, liseré à gauche
        // (bleu si sélectionnée, jaune si nouvelle).
        let mine = &message.sender == app.engine.me();
        let flow = app.style == TimelineStyle::Flow;
        let bubbles = app.style == TimelineStyle::Bubbles;
        let bg = match (selected, mine, flow) {
            (true, _, _) => theme::card_bg_sel(),
            (false, _, true) => theme::timeline_bg(),
            (false, true, false) => theme::own_card_bg(),
            (false, false, false) => theme::card_bg(),
        };
        // Largeur du texte de ce message : celle de la carte, ou celle du
        // contenu pour une bulle. Mes bulles sont poussées à droite.
        let inner = if bubbles {
            natural_width(app, message, is_new, text_max)
        } else {
            text_max
        };
        let shift = if bubbles && mine { text_max - inner } else { 0 };
        let start = t.lines.len();
        if !continuation && !(bubbles && mine) {
            // Aligné sur la ligne du nom (sous le bord de la carte).
            t.avatar(
                t.lines.len() + usize::from(!flow),
                1,
                user_key(&message.sender),
                AvatarSize::Large,
            );
        }
        let edge = if focused {
            theme::accent()
        } else if is_new {
            theme::unread()
        } else {
            // Couleur de l'auteur, la même que son avatar.
            color_of(&message.sender)
        };
        // Flux aéré : liseré seulement pour la sélection et la nouveauté.
        let edge_mark = if flow && !focused && !is_new {
            " "
        } else {
            "▌"
        };
        let lead = vec![marker.clone(), Span::raw(" ".repeat(CARD_X - 1 + shift))];
        let fill = Style::new().bg(bg);
        let row = |content: Vec<Span<'static>>| -> Line<'static> {
            let used = Line::from(content.clone()).width();
            let mut spans = lead.clone();
            spans.push(Span::styled(edge_mark, Style::new().fg(edge).bg(bg)));
            spans.push(Span::styled(" ", fill));
            spans.extend(content);
            spans.push(Span::styled(
                " ".repeat(inner.saturating_sub(used) + 1),
                fill,
            ));
            Line::from(spans)
        };
        if !flow {
            let mut top = lead.clone();
            top.push(Span::styled("▄".repeat(inner + 3), Style::new().fg(bg)));
            t.push(LineKind::Body(i), Line::from(top));
        }
        if !continuation {
            t.push(
                LineKind::Header(i),
                row(header(app, message, is_new, inner, bg)),
            );
        }
        let body_style = if message.redacted {
            Style::new()
                .fg(theme::dim())
                .bg(bg)
                .add_modifier(Modifier::ITALIC)
        } else {
            Style::new().fg(theme::text()).bg(bg)
        };
        if let Some(quoted) = &message.reply_to {
            t.push(
                LineKind::Body(i),
                row(vec![Span::styled(
                    truncate(&quote_line(app, room, quoted), inner),
                    Style::new()
                        .fg(theme::dim())
                        .bg(bg)
                        .add_modifier(Modifier::ITALIC),
                )]),
            );
        }
        if !message.body.is_empty() || message.attachment.is_none() {
            for line in body_lines(&message.body, message.redacted, inner) {
                t.push(LineKind::Body(i), row(styled(line, body_style)));
            }
        }
        if let Some(a) = message.attachment.as_ref().filter(|_| !message.redacted) {
            if let Some(path) = &a.preview {
                let size = preview_cells(a, inner);
                t.image(
                    t.lines.len(),
                    (CARD_X + 2 + shift) as u16,
                    size,
                    path.clone(),
                );
                for _ in 0..size.1 {
                    t.push(LineKind::Body(i), row(Vec::new()));
                }
            }
            t.push(
                LineKind::Body(i),
                row(vec![Span::styled(
                    truncate(&attachment_label(a), inner),
                    Style::new().fg(theme::accent()).bg(bg),
                )]),
            );
        }
        if !message.reactions.is_empty() {
            t.push(
                LineKind::Body(i),
                row(reaction_spans(app, &message.reactions, inner, bg)),
            );
        }
        if !flow {
            let mut bottom = lead.clone();
            bottom.push(Span::styled("▀".repeat(inner + 3), Style::new().fg(bg)));
            t.push(LineKind::Body(i), Line::from(bottom));
        }
        // Une ligne « en-tête » par message (lecture, clics), même sans nom.
        if !t.kinds[start..].contains(&LineKind::Header(i)) {
            t.kinds[start] = LineKind::Header(i);
        }

        // Le fil s'aligne sur la largeur de la carte.
        let thread_width = (CARD_X + card_max).min(width);
        thread_section(app, room, ui, &mut t, i, message, selected, thread_width);
    }
    t
}

/// « ↪ Alice : début du message cité ».
fn quote_line(app: &App, room: &Room, quoted: &engine::EventId) -> String {
    match room.find(quoted) {
        Some(m) => {
            let text = match (&m.attachment, m.body.is_empty()) {
                (Some(a), true) => format!("📎 {}", a.name),
                _ => format::plain(&m.body),
            };
            format!("↪ {} : {text}", app.engine.display_name(&m.sender))
        }
        None => "↪ réponse à un message plus ancien".into(),
    }
}

/// Largeur du contenu d'une bulle : la plus longue de ses lignes, dans la
/// limite de `max`.
fn natural_width(app: &App, message: &Message, is_new: bool, max: usize) -> usize {
    use unicode_width::UnicodeWidthStr;
    let reset = ratatui::style::Color::Reset;
    let mut width = Line::from(header(app, message, is_new, 0, reset)).width();
    for line in body_lines(&message.body, message.redacted, max) {
        width = width.max(line.iter().map(|(t, _)| t.width()).sum());
    }
    if let Some(a) = &message.attachment {
        width = width.max(attachment_label(a).width());
        if a.preview.is_some() {
            width = width.max(usize::from(preview_cells(a, max).0));
        }
    }
    if !message.reactions.is_empty() {
        width = width.max(Line::from(reaction_spans(app, &message.reactions, max, reset)).width());
    }
    width.clamp(12, max)
}

/// Texte d'un message mis en lignes, avec sa mise en forme (sauf un message
/// supprimé, affiché tel quel).
fn body_lines(body: &str, redacted: bool, width: usize) -> Vec<Vec<format::Piece>> {
    if redacted {
        return wrap(body, width)
            .into_iter()
            .map(|l| vec![(l, format::Kind::default())])
            .collect();
    }
    format::lines(body, width)
}

/// Morceaux mis en forme → spans, à partir du style du texte de la carte.
fn styled(pieces: Vec<format::Piece>, base: Style) -> Vec<Span<'static>> {
    pieces
        .into_iter()
        .map(|(text, kind)| {
            let mut style = base;
            if kind.bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            if kind.italic {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if kind.strike {
                style = style.add_modifier(Modifier::CROSSED_OUT);
            }
            if kind.code || kind.block {
                style = style.fg(theme::code()).bg(theme::code_bg());
            }
            if kind.link {
                style = style.fg(theme::accent()).add_modifier(Modifier::UNDERLINED);
            }
            if kind.quote {
                style = style.fg(theme::dim()).add_modifier(Modifier::ITALIC);
            }
            Span::styled(text, style)
        })
        .collect()
}

/// Nom (et marque « nouveau ») à gauche, heure à droite, sur `width` colonnes.
/// Réactions : « 👍 2  ❤️ 1 » ; celles que j'ai mises sont surlignées.
fn reaction_spans(
    app: &App,
    reactions: &[engine::Reaction],
    width: usize,
    bg: ratatui::style::Color,
) -> Vec<Span<'static>> {
    let me = app.engine.me();
    let mut spans = Vec::new();
    let mut used = 0;
    for reaction in reactions {
        let mine = reaction.by.iter().any(|(who, _)| who == me);
        let label = format!(" {} {} ", reaction.key, reaction.by.len());
        let w = Line::raw(label.as_str()).width() + 1;
        if used + w > width {
            break;
        }
        used += w;
        let style = if mine {
            Style::new().fg(theme::text()).bg(theme::accent_soft())
        } else {
            Style::new().fg(theme::text()).bg(theme::chip_bg())
        };
        spans.push(Span::styled(label, style));
        spans.push(Span::styled(" ", Style::new().bg(bg)));
    }
    spans
}

fn header(
    app: &App,
    message: &Message,
    is_new: bool,
    width: usize,
    bg: ratatui::style::Color,
) -> Vec<Span<'static>> {
    let name = app.engine.display_name(&message.sender).to_owned();
    let mut spans = vec![Span::styled(
        name,
        Style::new()
            .fg(color_of(&message.sender))
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    )];
    if message.orphan_of.is_some() {
        spans.push(Span::styled(
            "  ↳ dans un fil plus ancien",
            Style::new().fg(theme::dim()).bg(bg),
        ));
    }
    if message.mention {
        spans.push(Span::styled(
            "  @ te mentionne",
            Style::new()
                .fg(theme::mention())
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ));
    }
    if is_new {
        spans.push(Span::styled(
            "  ● nouveau",
            Style::new().fg(theme::unread()).bg(bg),
        ));
    }
    let time = if let Some(state) = delivery(message) {
        state.to_owned()
    } else if message.edited {
        format!("modifié · {}", message.time_label())
    } else {
        message.time_label()
    };
    let time_color = if message.failed {
        theme::mention()
    } else {
        theme::dim()
    };
    let used = Line::from(spans.clone()).width();
    let pad = width.saturating_sub(used + time.chars().count()).max(1);
    spans.push(Span::styled(" ".repeat(pad), Style::new().bg(bg)));
    spans.push(Span::styled(time, Style::new().fg(time_color).bg(bg)));
    spans
}

/// État d'un de mes messages que le serveur n'a pas encore accepté.
pub fn delivery(message: &engine::Message) -> Option<&'static str> {
    if message.failed {
        Some("non envoyé · Entrée : renvoyer")
    } else if message.pending {
        Some("en attente…")
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn thread_section(
    app: &App,
    room: &Room,
    ui: &RoomUi,
    t: &mut Timeline,
    i: usize,
    message: &Message,
    selected: bool,
    width: usize,
) {
    let replies = room.thread(&message.id);
    let target = Target::Thread(room.id.clone(), message.id.clone());
    let composing = app.composer.as_ref() == Some(&target);
    let draft = app.engine.draft(&target);
    if replies.is_empty() && !composing {
        t.block_end.push(t.lines.len() - 1);
        return;
    }
    let unread = room.unread_in_thread(&message.id);
    let expanded = ui.expanded.contains(&message.id) || composing;
    let rail_color = if unread > 0 {
        theme::unread()
    } else {
        theme::accent()
    };
    let rail = || {
        vec![
            Span::raw(" ".repeat(RAIL_X)),
            Span::styled("┃ ", Style::new().fg(rail_color)),
        ]
    };

    // Puce du fil : nombre de réponses, nouvelles, brouillon, participants.
    let mut chip = rail();
    chip.push(Span::styled(
        format!("💬 {}", plural(replies.len(), "réponse", "réponses")),
        Style::new()
            .fg(theme::accent())
            .add_modifier(Modifier::BOLD),
    ));
    if unread > 0 {
        chip.push(Span::styled(
            format!(" · {}", plural(unread, "nouvelle", "nouvelles")),
            Style::new()
                .fg(theme::unread())
                .add_modifier(Modifier::BOLD),
        ));
    }
    if !draft.is_empty() && !composing {
        chip.push(Span::styled(
            " · brouillon",
            Style::new().fg(theme::draft()),
        ));
    }
    let mut participants: Vec<&engine::UserId> = Vec::new();
    for reply in replies.iter().rev() {
        if !participants.contains(&&reply.sender) && participants.len() < 3 {
            participants.push(&reply.sender);
        }
    }
    let chip_line = t.lines.len();
    chip.push(Span::raw("  "));
    for user in participants {
        let col = Line::from(chip.clone()).width();
        t.avatar(chip_line, col as u16, user_key(user), AvatarSize::Small);
        chip.push(Span::raw("   "));
    }
    if selected {
        let hint = if expanded {
            "Entrée replier · r répondre"
        } else {
            "Entrée déplier · r répondre"
        };
        chip.push(Span::styled(
            format!(" {hint}"),
            Style::new().fg(theme::dim()),
        ));
    }
    t.push(LineKind::Summary(i), Line::from(chip));

    if !expanded {
        if let Some(last) = replies.last() {
            let name = app.engine.display_name(&last.sender).to_owned();
            let preview = truncate(
                &format!("{name} : {}", last.body),
                width.saturating_sub(RAIL_X + 3),
            );
            let mut line = rail();
            line.push(Span::styled(preview, Style::new().fg(theme::dim())));
            t.push(LineKind::Preview(i), Line::from(line));
        }
        t.block_end.push(t.lines.len() - 1);
        return;
    }
    t.block_end.push(chip_line);

    let start = ui.thread_start(room, &message.id);
    if start > 0 {
        let mut line = rail();
        line.push(Span::styled(
            format!("▴ voir les {start} réponses précédentes"),
            Style::new().fg(theme::accent()),
        ));
        t.push(LineKind::Earlier(i), Line::from(line));
    }
    let chosen = if selected { app.selected_reply() } else { None };
    let text_max = width.saturating_sub(RAIL_X + 2 + 4 + 1).max(8);
    for (r, reply) in replies.iter().enumerate().skip(start) {
        // Réponse choisie : même fond que la carte sélectionnée.
        let bg = if chosen == Some(r) {
            theme::card_bg_sel()
        } else {
            theme::thread_bg()
        };
        let fill = Style::new().bg(bg);
        let first_line = t.lines.len();
        let new = !room.is_reply_read(&message.id, r) || ui.fresh.contains(&reply.id);
        let line_index = t.lines.len();
        t.avatar(
            line_index,
            (RAIL_X + 2) as u16,
            user_key(&reply.sender),
            AvatarSize::Small,
        );
        let mut head = rail();
        head.push(Span::styled("   ", fill));
        head.push(Span::styled(
            app.engine.display_name(&reply.sender).to_owned(),
            Style::new()
                .fg(color_of(&reply.sender))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ));
        head.push(Span::styled(
            match delivery(reply) {
                Some(state) => format!("  {state}"),
                None => format!("  {}", reply.time_label()),
            },
            Style::new()
                .fg(if reply.failed {
                    theme::mention()
                } else {
                    theme::dim()
                })
                .bg(bg),
        ));
        if reply.edited {
            head.push(Span::styled(
                "  modifié",
                Style::new().fg(theme::dim()).bg(bg),
            ));
        }
        if reply.mention {
            head.push(Span::styled(
                "  @ te mentionne",
                Style::new()
                    .fg(theme::mention())
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if new {
            head.push(Span::styled(
                "  ● nouveau",
                Style::new().fg(theme::unread()).bg(bg),
            ));
        }
        t.push(LineKind::Reply(i, r), fill_line(head, width, fill));
        let reply_style = if reply.redacted {
            fill.fg(theme::dim()).add_modifier(Modifier::ITALIC)
        } else {
            fill
        };
        if !reply.body.is_empty() || reply.attachment.is_none() {
            for pieces in body_lines(&reply.body, reply.redacted, text_max) {
                let mut line = rail();
                line.push(Span::styled("   ", reply_style));
                line.extend(styled(pieces, reply_style));
                t.push(LineKind::ReplyBody(i, r), fill_line(line, width, fill));
            }
        }
        if let Some(a) = reply.attachment.as_ref().filter(|_| !reply.redacted) {
            if let Some(path) = &a.preview {
                let size = preview_cells(a, text_max);
                let col = Line::from(rail()).width() + 3;
                t.image(t.lines.len(), col as u16, size, path.clone());
                for _ in 0..size.1 {
                    t.push(LineKind::ReplyBody(i, r), fill_line(rail(), width, fill));
                }
            }
            let mut line = rail();
            line.push(Span::styled(
                format!("   {}", truncate(&attachment_label(a), text_max)),
                fill.fg(theme::accent()),
            ));
            t.push(LineKind::ReplyBody(i, r), fill_line(line, width, fill));
        }
        if !reply.reactions.is_empty() {
            let mut line = rail();
            line.push(Span::styled("   ", fill));
            line.extend(reaction_spans(app, &reply.reactions, text_max, bg));
            t.push(LineKind::ReplyBody(i, r), fill_line(line, width, fill));
        }
        t.reply_lines
            .insert((i, r), (first_line, t.lines.len() - 1));
    }

    if composing {
        let inner = width.saturating_sub(RAIL_X + 2 + 4 + 1).max(10);
        let accent = Style::new().fg(theme::accent());
        let title = " Répondre dans le fil ";
        let mut top = rail();
        top.push(Span::styled(
            format!(
                "╭{title}{}╮",
                "─".repeat((inner + 2).saturating_sub(title.chars().count()))
            ),
            accent,
        ));
        t.push(LineKind::Composer, Line::from(top));
        let mut middle = rail();
        middle.push(Span::styled("│ ", accent));
        let shown = truncate_left(draft, inner - 1);
        middle.push(Span::raw(shown.clone()));
        middle.push(Span::styled("▏", accent));
        middle.push(Span::raw(
            " ".repeat((inner - 1).saturating_sub(shown.chars().count())),
        ));
        middle.push(Span::styled(" │", accent));
        t.composer_line = Some(t.lines.len());
        t.push(LineKind::Composer, Line::from(middle));
        let mut bottom = rail();
        bottom.push(Span::styled(format!("╰{}╯", "─".repeat(inner + 2)), accent));
        t.push(LineKind::Composer, Line::from(bottom));
    }
}

/// Garde la fin du texte quand il dépasse (on voit ce qu'on tape).
fn truncate_left(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        text.to_owned()
    } else {
        let mut out = String::from("…");
        out.extend(text.chars().skip(count - width + 1));
        out
    }
}

fn fill_line(mut spans: Vec<Span<'static>>, width: usize, fill: Style) -> Line<'static> {
    let used = Line::from(spans.clone()).width();
    if used < width {
        spans.push(Span::styled(" ".repeat(width - used), fill));
    }
    Line::from(spans)
}
