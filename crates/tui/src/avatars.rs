//! Avatars en image (protocole graphique kitty dans Rex, demi-blocs ailleurs).
//! Au jalon 1, les avatars sont des images fictives intégrées au binaire.

use std::collections::HashMap;

use engine::{RoomId, UserId};
use ratatui::layout::Size;
use ratatui_image::Resize;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::Protocol;

/// Grand avatar : 4 colonnes × 2 lignes (à peu près carré). Petit : 2 × 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AvatarSize {
    Large,
    Small,
    /// Logo complet de l'application, en bas de la barre latérale : 28 × 14.
    Logo,
    /// Logo de l'écran d'ouverture : 48 × 24.
    Splash,
}

impl AvatarSize {
    pub fn cells(self) -> (u16, u16) {
        match self {
            AvatarSize::Large => (4, 2),
            AvatarSize::Small => (2, 1),
            AvatarSize::Logo => (28, 14),
            AvatarSize::Splash => (48, 24),
        }
    }
}

const ASSETS: [(&str, &[u8]); 8] = [
    ("logo", include_bytes!("../assets/avatars/logo.png")),
    // Icône de l'application.
    ("app", include_bytes!("../assets/avatars/app.png")),
    ("alice", include_bytes!("../assets/avatars/alice.png")),
    ("bob", include_bytes!("../assets/avatars/bob.png")),
    ("chloe", include_bytes!("../assets/avatars/chloe.png")),
    ("moi", include_bytes!("../assets/avatars/moi.png")),
    ("salon-a", include_bytes!("../assets/avatars/salon-a.png")),
    ("salon-b", include_bytes!("../assets/avatars/salon-b.png")),
];

#[derive(Default)]
pub struct Avatars {
    images: HashMap<(String, AvatarSize), Protocol>,
}

impl Avatars {
    /// Prépare chaque avatar une fois, dans les deux tailles, pour le protocole détecté.
    pub fn load(picker: &Picker) -> Self {
        Self::prepare(
            picker,
            |key| key != "logo",
            &[AvatarSize::Large, AvatarSize::Small],
        )
    }

    /// Le logo seul, pour l'écran d'ouverture : prêt avant tout le reste.
    pub fn logo(picker: &Picker) -> Self {
        Self::prepare(
            picker,
            |key| key == "logo",
            &[AvatarSize::Splash, AvatarSize::Logo],
        )
    }

    fn prepare(picker: &Picker, keep: impl Fn(&str) -> bool, sizes: &[AvatarSize]) -> Self {
        let mut images = HashMap::new();
        for (key, bytes) in ASSETS.into_iter().filter(|(key, _)| keep(key)) {
            let Ok(image) = image::load_from_memory(bytes) else {
                continue;
            };
            for &size in sizes {
                let (w, h) = size.cells();
                if let Ok(protocol) =
                    picker.new_protocol(image.clone(), Size::new(w, h), Resize::Fit(None))
                {
                    images.insert((key.to_owned(), size), protocol);
                }
            }
        }
        Avatars { images }
    }

    pub fn get(&self, key: &str, size: AvatarSize) -> Option<&Protocol> {
        self.images.get(&(key.to_owned(), size))
    }
}

/// `@alice:fictif` → `alice`.
pub fn user_key(user: &UserId) -> String {
    local_part(&user.0)
}

/// `!salon-a:fictif` → `salon-a`.
pub fn room_key(room: &RoomId) -> String {
    local_part(&room.0)
}

fn local_part(id: &str) -> String {
    let id = id.trim_start_matches(['@', '!', '#']);
    id.split(':').next().unwrap_or(id).to_owned()
}
