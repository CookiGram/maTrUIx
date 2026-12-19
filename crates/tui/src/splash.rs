//! Écran d'ouverture : le cochon s'affiche dès le lancement, pendant que la
//! fenêtre se connecte au moteur et prépare ses images ; une fois tout prêt,
//! une pluie de caractères verts à la Matrix l'efface en révélant l'interface.
//! Seule animation de l'application (un peu plus d'une seconde, toute touche
//! l'écourte) ; ensuite, on ne redessine plus qu'après un événement.
//!
//! Chaque image : l'interface est dessinée, puis l'écran d'ouverture par-dessus,
//! sauf là où la pluie est passée. Les images de l'interface (avatars) sont
//! envoyées au terminal dès la première image, sans être affichées : la
//! bibliothèque ne les envoie qu'une fois, et une cellule cachée les perdrait.

use std::io::Write;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{self, Event};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Clear};
use ratatui_image::Image;
use ratatui_image::picker::Picker;

use crate::app::App;
use crate::avatars::{AvatarSize, Avatars};
use crate::ui::theme;

/// Durée d'une image de l'animation.
const FRAME: Duration = Duration::from_millis(40);
/// Durée minimale du cochon entier avant la pluie, chargement compris.
const HOLD: Duration = Duration::from_millis(320);
/// Longueur de la traînée lumineuse derrière la tête de chaque colonne.
const TRAIL: i32 = 6;
/// Retard maximal d'une colonne au départ, en lignes.
const MAX_DELAY: i32 = 16;

/// Le cochon à l'écran, en attendant que l'interface soit prête.
pub struct Splash {
    images: Avatars,
    size: AvatarSize,
    logo: Rect,
    shown: Instant,
}

impl Splash {
    /// Affiche le cochon tout de suite. `None` si la fenêtre est trop petite.
    pub fn show(terminal: &mut DefaultTerminal, picker: &Picker) -> std::io::Result<Option<Self>> {
        let area = terminal.size()?;
        let size = [AvatarSize::Splash, AvatarSize::Logo]
            .into_iter()
            .find(|s| {
                let (w, h) = s.cells();
                w + 2 <= area.width && h + 2 <= area.height
            });
        let Some(size) = size else {
            return Ok(None);
        };
        let (w, h) = size.cells();
        let splash = Splash {
            images: Avatars::logo(picker),
            size,
            logo: Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h),
            shown: Instant::now(),
        };
        terminal.draw(|f| splash.cover(f))?;
        Ok(Some(splash))
    }

    /// Une fois l'interface prête : la pluie efface le cochon et la révèle.
    pub fn rain(self, terminal: &mut DefaultTerminal, app: &mut App) -> std::io::Result<()> {
        // Le cochon reste un instant entier, même si le chargement a été rapide.
        let rest = HOLD.saturating_sub(self.shown.elapsed());
        if event::poll(rest)? && matches!(event::read()?, Event::Key(_) | Event::Mouse(_)) {
            return Ok(());
        }
        let area = terminal.size()?;
        let bottom = i32::from(area.height);
        for frame in 0.. {
            let start = Instant::now();
            let mut uploads = Vec::new();
            terminal.draw(|f| self.draw(f, app, frame, &mut uploads))?;
            if !uploads.is_empty() {
                // Images de l'interface : envoyées maintenant, affichées quand la
                // pluie les découvre.
                let mut out = std::io::stdout();
                for upload in &uploads {
                    out.write_all(upload.as_bytes())?;
                }
                out.flush()?;
            }
            // Fin : la traînée de chaque colonne a quitté l'écran, l'interface est entière.
            if (0..area.width).all(|x| head(x, frame) - TRAIL >= bottom) {
                break;
            }
            let wait = FRAME.saturating_sub(start.elapsed());
            if event::poll(wait)? && matches!(event::read()?, Event::Key(_) | Event::Mouse(_)) {
                break;
            }
        }
        Ok(())
    }

    /// Fond uni et cochon au centre, sur tout l'écran.
    fn cover(&self, f: &mut Frame) {
        let area = f.area();
        f.render_widget(Clear, area);
        f.render_widget(Block::new().style(Style::new().bg(theme::app_bg())), area);
        if let Some(protocol) = self.images.get("logo", self.size) {
            f.render_widget(Image::new(protocol), self.logo);
        }
    }

    fn draw(&self, f: &mut Frame, app: &mut App, t: i32, uploads: &mut Vec<String>) {
        // L'interface, mise de côté avec ses envois d'images retirés.
        crate::ui::draw(f, app);
        let mut ui = f.buffer_mut().clone();
        take_uploads(&mut ui, uploads);

        // Le cochon par-dessus, sauf là où la pluie est passée.
        self.cover(f);
        let area = f.area();
        let buf = f.buffer_mut();
        for x in area.left()..area.right() {
            let head = head(x, t);
            for y in area.top()..area.bottom() {
                let age = head - i32::from(y);
                if age < 0 {
                    continue;
                }
                let under = ui[(x, y)].clone();
                let cell = &mut buf[(x, y)];
                if age > TRAIL {
                    // La pluie est passée : l'interface apparaît.
                    *cell = under;
                    continue;
                }
                // Tête blanche, traînée verte qui s'éteint, sur le fond de l'interface.
                let fg = if age == 0 {
                    Color::Rgb(220, 255, 225)
                } else {
                    Color::Rgb(20, 230 - (age as u8) * 25, 70)
                };
                let bg = match under.bg {
                    Color::Reset => theme::app_bg(),
                    bg => bg,
                };
                cell.reset();
                cell.set_char(glyph(u32::from(x), u32::from(y), t as u32));
                cell.set_style(Style::new().fg(fg).bg(bg).add_modifier(if age == 0 {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }));
            }
        }
    }
}

/// Retire des cellules les envois d'images (séquences kitty `ESC _G … ESC \`)
/// et les met dans `uploads`.
fn take_uploads(buf: &mut Buffer, uploads: &mut Vec<String>) {
    for cell in buf.content.iter_mut() {
        let symbol = cell.symbol();
        if !symbol.starts_with('\x1b') {
            continue;
        }
        if let Some(end) = symbol.rfind("\x1b\\") {
            let (upload, rest) = symbol.split_at(end + 2);
            uploads.push(upload.to_owned());
            let rest = rest.to_owned();
            cell.set_symbol(&rest);
        }
    }
}

/// Ligne de la tête de pluie de la colonne `x` à l'instant `t` : chaque
/// colonne part du haut avec son propre retard et sa propre vitesse.
fn head(x: u16, t: i32) -> i32 {
    let delay = (hash(u32::from(x), 7) % MAX_DELAY as u32) as i32;
    let speed = if hash(u32::from(x), 11).is_multiple_of(3) {
        3
    } else {
        2
    };
    (t * speed - delay).max(-1)
}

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
