//! Avatars en image (protocole graphique kitty dans Rex, demi-blocs ailleurs).
//! Au jalon 1, les avatars sont des images fictives intégrées au binaire.

use std::cell::RefCell;
use std::collections::HashMap;

use engine::{RoomId, UserId};
use ratatui::Frame;
use ratatui::layout::{Rect, Size};
use ratatui_image::picker::{Capability, Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};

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
    /// Images intégrées (maquette, logo).
    images: HashMap<(String, AvatarSize), Protocol>,
    /// Pour préparer à la demande les vignettes du serveur.
    picker: Option<Picker>,
    /// Vignettes du serveur déjà préparées (`None` : illisible), par fichier et taille.
    files: RefCell<HashMap<(String, AvatarSize), Option<Protocol>>>,
    /// Aperçus d'images, par fichier et taille en cellules.
    previews: RefCell<HashMap<(String, u16, u16), Option<Protocol>>>,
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
        Avatars {
            images,
            picker: Some(picker.clone()),
            files: RefCell::default(),
            previews: RefCell::default(),
        }
    }

    pub fn get(&self, key: &str, size: AvatarSize) -> Option<&Protocol> {
        self.images.get(&(key.to_owned(), size))
    }

    /// Dessine l'avatar de `key` (`@personne` ou `!salon`) : vignette du serveur
    /// (`file`) si elle existe, sinon image de la maquette. Faux si aucune image.
    pub fn render(
        &self,
        frame: &mut Frame,
        key: &str,
        file: Option<&str>,
        size: AvatarSize,
        area: Rect,
    ) -> bool {
        if let Some(file) = file {
            let mut files = self.files.borrow_mut();
            let entry = files
                .entry((file.to_owned(), size))
                .or_insert_with(|| self.prepare_file(file, key.starts_with('@'), size));
            if let Some(protocol) = entry {
                frame.render_widget(Image::new(protocol), area);
                return true;
            }
        }
        // Personnes et salons fictifs de la maquette seulement.
        if key.ends_with(":fictif")
            && let Some(protocol) = self.images.get(&(local_part(key), size))
        {
            frame.render_widget(Image::new(protocol), area);
            return true;
        }
        false
    }

    /// Aperçu d'image (pièce jointe), mis à l'échelle dans `area`.
    pub fn render_preview(&self, frame: &mut Frame, path: &str, area: Rect) {
        let mut previews = self.previews.borrow_mut();
        let entry = previews
            .entry((path.to_owned(), area.width, area.height))
            .or_insert_with(|| {
                let picker = self.picker.as_ref()?;
                let image = image::ImageReader::open(path)
                    .ok()?
                    .with_guessed_format()
                    .ok()?
                    .decode()
                    .ok()?;
                picker
                    .new_protocol(image, Size::new(area.width, area.height), Resize::Fit(None))
                    .ok()
            });
        if let Some(protocol) = entry {
            frame.render_widget(Image::new(protocol), area);
        }
    }

    /// Taille réelle en cellules d'un aperçu déjà affiché.
    pub fn preview_size(&self, path: &str, area: (u16, u16)) -> Option<Size> {
        let previews = self.previews.borrow();
        let shown = previews.get(&(path.to_owned(), area.0, area.1))?;
        shown.as_ref().map(Protocol::size)
    }

    /// Taille d'une cellule en pixels, et transmission compressée ou non ;
    /// `None` si le terminal n'affiche pas les images kitty (pas d'animation).
    pub fn animation(&self) -> Option<((u16, u16), bool)> {
        let picker = self.picker.as_ref()?;
        let font = picker.font_size();
        (picker.protocol_type() == ProtocolType::Kitty).then(|| {
            let compress = picker
                .capabilities()
                .contains(&Capability::KittyCompression);
            ((font.width, font.height), compress)
        })
    }

    /// Vignette du serveur : rognée en carré, découpée en rond (personne) ou en
    /// carré arrondi (salon), comme les avatars de la maquette.
    fn prepare_file(&self, file: &str, round: bool, size: AvatarSize) -> Option<Protocol> {
        let picker = self.picker.as_ref()?;
        // Fichier du cache sans extension : format reconnu au contenu.
        let image = image::ImageReader::open(file)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?;
        let side = image.width().min(image.height());
        let mut image = image
            .crop_imm(
                (image.width() - side) / 2,
                (image.height() - side) / 2,
                side,
                side,
            )
            .to_rgba8();
        mask(&mut image, round);
        let (w, h) = size.cells();
        picker
            .new_protocol(
                image::DynamicImage::ImageRgba8(image),
                Size::new(w, h),
                Resize::Fit(None),
            )
            .ok()
    }
}

/// Rend transparent ce qui est hors du rond, ou hors des coins arrondis.
fn mask(image: &mut image::RgbaImage, round: bool) {
    let side = image.width() as f32;
    let radius = if round { side / 2.0 } else { side * 0.22 };
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        // Distance au coin arrondi le plus proche (0 dans la partie droite).
        let cx = px.clamp(radius, side - radius);
        let cy = py.clamp(radius, side - radius);
        let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
        let alpha = (radius - d + 0.5).clamp(0.0, 1.0);
        pixel[3] = (f32::from(pixel[3]) * alpha) as u8;
    }
}

/// Clé d'avatar d'une personne : son identifiant (`@alice:fictif`).
pub fn user_key(user: &UserId) -> String {
    user.0.clone()
}

/// Clé d'avatar d'un salon : son identifiant (`!salon-a:fictif`).
pub fn room_key(room: &RoomId) -> String {
    room.0.clone()
}

/// `@alice:fictif` → `alice`.
pub fn local_part(id: &str) -> String {
    let id = id.trim_start_matches(['@', '!', '#']);
    id.split(':').next().unwrap_or(id).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vignette_du_cache_sans_extension() {
        let dir = std::env::temp_dir().join(format!("mx-avatar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("serveur_AbCdEf");
        std::fs::write(&file, ASSETS[0].1).unwrap();
        let avatars = Avatars {
            picker: Some(Picker::halfblocks()),
            ..Avatars::default()
        };
        let path = file.to_string_lossy();
        assert!(
            avatars
                .prepare_file(&path, true, AvatarSize::Large)
                .is_some()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
