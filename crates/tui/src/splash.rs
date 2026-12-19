//! Écran d'ouverture : le cochon au centre, effacé par une pluie de caractères
//! verts à la Matrix. Seule animation de l'application (environ 2 s, toute
//! touche l'écourte) ; ensuite, on ne redessine plus qu'après un événement.
//!
//! Le logo est une image (protocole kitty à cellules réservées) : chaque
//! cellule écrite par la pluie remplace la cellule d'image correspondante,
//! ce qui efface le cochon colonne par colonne.

use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::Block;

use crate::app::App;
use crate::avatars::AvatarSize;
use crate::ui::{render_avatar, theme};

/// Durée d'une image de l'animation.
const FRAME: Duration = Duration::from_millis(40);
/// Pause avec le cochon entier avant la pluie.
const HOLD: u32 = 6;
/// Longueur de la traînée lumineuse derrière la tête de chaque colonne.
const TRAIL: i32 = 6;
/// Retard maximal d'une colonne au départ, en lignes.
const MAX_DELAY: i32 = 16;

pub fn play(terminal: &mut DefaultTerminal, app: &App) -> std::io::Result<()> {
    let area = terminal.size()?;
    let size = [AvatarSize::Splash, AvatarSize::Logo]
        .into_iter()
        .find(|s| {
            let (w, h) = s.cells();
            w + 2 <= area.width && h + 2 <= area.height
        });
    let Some(size) = size else {
        return Ok(());
    };
    let (w, h) = size.cells();
    let logo = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    // S'arrête dès que la traînée de chaque colonne a passé le bas du logo.
    for frame in 0.. {
        let start = Instant::now();
        terminal.draw(|f| draw(f, app, size, logo, frame))?;
        let t = frame - HOLD as i32;
        if (logo.left()..logo.right()).all(|x| head(x, t, logo) - TRAIL > i32::from(logo.bottom()))
        {
            break;
        }
        let wait = FRAME.saturating_sub(start.elapsed());
        if event::poll(wait)? && matches!(event::read()?, Event::Key(_) | Event::Mouse(_)) {
            break;
        }
    }
    Ok(())
}

fn draw(f: &mut Frame, app: &App, size: AvatarSize, logo: Rect, frame: i32) {
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(theme::APP_BG)), area);
    render_avatar(f, app, "logo", size, logo.x, logo.y);
    let t = frame - HOLD as i32;
    if t < 0 {
        return;
    }
    let buf = f.buffer_mut();
    for x in area.left()..area.right() {
        let head = head(x, t, logo);
        for y in area.top()..area.bottom() {
            let row = i32::from(y);
            if row > head {
                continue;
            }
            let inside = logo.contains((x, y).into());
            let age = head - row;
            let cell = &mut buf[(x, y)];
            if age <= TRAIL {
                // Tête blanche, traînée verte qui s'éteint.
                let fg = if age == 0 {
                    Color::Rgb(220, 255, 225)
                } else {
                    let g = 230 - (age as u8) * 25;
                    Color::Rgb(20, g, 70)
                };
                let glyph = glyph(u32::from(x), u32::from(y), frame as u32);
                cell.set_char(glyph);
                cell.set_style(
                    Style::new()
                        .fg(fg)
                        .bg(theme::APP_BG)
                        .add_modifier(if age == 0 {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                );
            } else if inside {
                // Derrière la pluie, le cochon est effacé.
                cell.set_char(' ');
                cell.set_style(Style::new().bg(theme::APP_BG));
            }
        }
    }
}

/// Ligne de la tête de pluie de la colonne `x` à l'instant `t` : chaque
/// colonne part avec son propre retard et sa propre vitesse.
fn head(x: u16, t: i32, logo: Rect) -> i32 {
    let delay = (hash(u32::from(x), 7) % MAX_DELAY as u32) as i32;
    let speed = if hash(u32::from(x), 11).is_multiple_of(3) {
        3
    } else {
        2
    };
    (t * speed - delay).max(-1) + i32::from(logo.top()) - 4
}

/// Katakana demi-chasse et chiffres, comme dans le film.
fn glyph(x: u32, y: u32, frame: u32) -> char {
    const DIGITS: &str = "0123456789";
    let n = hash(x * 131 + y, frame / 3);
    if n.is_multiple_of(4) {
        DIGITS.chars().nth((n / 4 % 10) as usize).unwrap_or('0')
    } else {
        char::from_u32(0xFF66 + n % 56).unwrap_or('ｱ')
    }
}

fn hash(a: u32, b: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0xC2B2_AE3D);
    h ^ (h >> 13)
}
