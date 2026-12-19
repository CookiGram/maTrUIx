//! Palettes de couleurs de l'interface. La palette courante se choisit à
//! l'exécution (`T`) et se garde dans la configuration ; chaque dessin relit
//! ses couleurs ici.
//!
//! Les palettes reprises reproduisent les couleurs publiées par leurs
//! auteurs : Catppuccin (MIT), Tokyo Night (MIT), Nord (MIT), Gruvbox (MIT),
//! Dracula (MIT).

use std::sync::atomic::{AtomicUsize, Ordering};

use ratatui::style::Color;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Nom gardé dans la configuration.
    pub id: &'static str,
    /// Nom affiché.
    pub name: &'static str,
    pub accent: Color,
    pub unread: Color,
    pub draft: Color,
    pub dim: Color,
    pub border: Color,
    pub text: Color,
    /// Fonds : fenêtre, colonnes, puis cartes plus claires.
    pub app_bg: Color,
    pub sidebar_bg: Color,
    pub timeline_bg: Color,
    pub composer_bg: Color,
    pub card_bg: Color,
    pub own_card_bg: Color,
    pub card_bg_sel: Color,
    pub thread_bg: Color,
    pub panel_sel: Color,
    /// Mentions : distinct du jaune des non-lus.
    pub mention: Color,
    /// Pastilles des réactions ; les miennes sur `accent_soft`.
    pub chip_bg: Color,
    pub accent_soft: Color,
    /// Code en ligne et blocs de code.
    pub code: Color,
    pub code_bg: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const PALETTES: [Palette; 6] = [
    Palette {
        id: "bleu-nuit",
        name: "Bleu nuit",
        accent: rgb(0x5ab4dc),
        unread: rgb(0xf0be3c),
        draft: rgb(0xc882dc),
        dim: rgb(0x7d8391),
        border: rgb(0x484e5e),
        text: rgb(0xdee2ea),
        app_bg: rgb(0x0a0d18),
        sidebar_bg: rgb(0x0f152a),
        timeline_bg: rgb(0x181d2c),
        composer_bg: rgb(0x20273c),
        card_bg: rgb(0x293248),
        own_card_bg: rgb(0x352c50),
        card_bg_sel: rgb(0x344668),
        thread_bg: rgb(0x1c2336),
        panel_sel: rgb(0x24345c),
        mention: rgb(0xf06e96),
        chip_bg: rgb(0x3a445e),
        accent_soft: rgb(0x2d5c78),
        code: rgb(0xa0dcaa),
        code_bg: rgb(0x141a28),
    },
    Palette {
        id: "catppuccin",
        name: "Catppuccin Mocha",
        accent: rgb(0x89b4fa),
        unread: rgb(0xf9e2af),
        draft: rgb(0xcba6f7),
        dim: rgb(0x7f849c),
        border: rgb(0x45475a),
        text: rgb(0xcdd6f4),
        app_bg: rgb(0x11111b),
        sidebar_bg: rgb(0x181825),
        timeline_bg: rgb(0x1e1e2e),
        composer_bg: rgb(0x262637),
        card_bg: rgb(0x313244),
        own_card_bg: rgb(0x3b3150),
        card_bg_sel: rgb(0x45475a),
        thread_bg: rgb(0x24243a),
        panel_sel: rgb(0x313244),
        mention: rgb(0xf38ba8),
        chip_bg: rgb(0x45475a),
        accent_soft: rgb(0x3e5079),
        code: rgb(0xa6e3a1),
        code_bg: rgb(0x181825),
    },
    Palette {
        id: "tokyo-night",
        name: "Tokyo Night",
        accent: rgb(0x7aa2f7),
        unread: rgb(0xe0af68),
        draft: rgb(0xbb9af7),
        dim: rgb(0x737aa2),
        border: rgb(0x414868),
        text: rgb(0xc0caf5),
        app_bg: rgb(0x13131a),
        sidebar_bg: rgb(0x16161e),
        timeline_bg: rgb(0x1a1b26),
        composer_bg: rgb(0x1f2233),
        card_bg: rgb(0x292e42),
        own_card_bg: rgb(0x33294a),
        card_bg_sel: rgb(0x343b58),
        thread_bg: rgb(0x1f2335),
        panel_sel: rgb(0x283457),
        mention: rgb(0xf7768e),
        chip_bg: rgb(0x3b4261),
        accent_soft: rgb(0x3d59a1),
        code: rgb(0x9ece6a),
        code_bg: rgb(0x16161e),
    },
    Palette {
        id: "nord",
        name: "Nord",
        accent: rgb(0x88c0d0),
        unread: rgb(0xebcb8b),
        draft: rgb(0xb48ead),
        dim: rgb(0x8890a0),
        border: rgb(0x4c566a),
        text: rgb(0xeceff4),
        app_bg: rgb(0x20242c),
        sidebar_bg: rgb(0x242933),
        timeline_bg: rgb(0x2e3440),
        composer_bg: rgb(0x353c4a),
        card_bg: rgb(0x3b4252),
        own_card_bg: rgb(0x463f55),
        card_bg_sel: rgb(0x434c5e),
        thread_bg: rgb(0x323946),
        panel_sel: rgb(0x3b4252),
        mention: rgb(0xbf616a),
        chip_bg: rgb(0x4c566a),
        accent_soft: rgb(0x5e81ac),
        code: rgb(0xa3be8c),
        code_bg: rgb(0x272c36),
    },
    Palette {
        id: "gruvbox",
        name: "Gruvbox",
        accent: rgb(0x83a598),
        unread: rgb(0xfabd2f),
        draft: rgb(0xd3869b),
        dim: rgb(0x928374),
        border: rgb(0x504945),
        text: rgb(0xebdbb2),
        app_bg: rgb(0x161819),
        sidebar_bg: rgb(0x1d2021),
        timeline_bg: rgb(0x282828),
        composer_bg: rgb(0x32302f),
        card_bg: rgb(0x3c3836),
        own_card_bg: rgb(0x46353d),
        card_bg_sel: rgb(0x504945),
        thread_bg: rgb(0x2e2c2b),
        panel_sel: rgb(0x3c3836),
        mention: rgb(0xfb4934),
        chip_bg: rgb(0x504945),
        accent_soft: rgb(0x45605a),
        code: rgb(0xb8bb26),
        code_bg: rgb(0x1d2021),
    },
    Palette {
        id: "dracula",
        name: "Dracula",
        accent: rgb(0x8be9fd),
        unread: rgb(0xf1fa8c),
        draft: rgb(0xbd93f9),
        dim: rgb(0x6272a4),
        border: rgb(0x44475a),
        text: rgb(0xf8f8f2),
        app_bg: rgb(0x191a21),
        sidebar_bg: rgb(0x21222c),
        timeline_bg: rgb(0x282a36),
        composer_bg: rgb(0x2f3241),
        card_bg: rgb(0x383a4a),
        own_card_bg: rgb(0x40385a),
        card_bg_sel: rgb(0x44475a),
        thread_bg: rgb(0x2c2e3c),
        panel_sel: rgb(0x383a4a),
        mention: rgb(0xff79c6),
        chip_bg: rgb(0x44475a),
        accent_soft: rgb(0x4a5c8c),
        code: rgb(0x50fa7b),
        code_bg: rgb(0x21222c),
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn palette() -> &'static Palette {
    &PALETTES[CURRENT.load(Ordering::Relaxed) % PALETTES.len()]
}

/// Palette choisie par son nom de configuration (inconnu : la première).
pub fn select(id: &str) {
    let index = PALETTES.iter().position(|p| p.id == id).unwrap_or(0);
    CURRENT.store(index, Ordering::Relaxed);
}

/// Passe à la palette suivante ; renvoie la nouvelle.
pub fn next() -> &'static Palette {
    let index = (CURRENT.load(Ordering::Relaxed) + 1) % PALETTES.len();
    CURRENT.store(index, Ordering::Relaxed);
    palette()
}

#[cfg(test)]
fn current() -> &'static Palette {
    palette()
}

macro_rules! colors {
    ($($name:ident),* $(,)?) => {
        $(
            pub fn $name() -> Color {
                palette().$name
            }
        )*
    };
}

colors!(
    accent,
    unread,
    draft,
    dim,
    border,
    text,
    app_bg,
    sidebar_bg,
    timeline_bg,
    composer_bg,
    card_bg,
    own_card_bg,
    card_bg_sel,
    thread_bg,
    panel_sel,
    mention,
    chip_bg,
    accent_soft,
    code,
    code_bg,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choisir_et_parcourir_les_palettes() {
        select("nord");
        assert_eq!(current().name, "Nord");
        assert_eq!(next().id, "gruvbox");
        select("inconnue");
        assert_eq!(current().id, "bleu-nuit");
        let ids: std::collections::HashSet<_> = PALETTES.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), PALETTES.len());
    }
}
