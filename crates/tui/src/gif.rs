//! Lecture des GIF animés, pour le seul message sélectionné.
//!
//! Un fil à part décode les images une à une, attend entre deux et les envoie à
//! la boucle principale : elle reste sans minuterie, et la mémoire ne dépend pas
//! de la longueur du GIF. Toutes portent le même numéro d'image kitty, donc
//! chacune remplace la précédente dans le terminal.

use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, Limits, RgbaImage, imageops};
use ratatui::layout::Size;
use ratatui_image::protocol::{Protocol, kitty::Kitty};

/// Au-delà, l'animation s'arrête d'elle-même sur l'image fixe.
const PLAY: Duration = Duration::from_secs(30);
/// Pas plus de 15 images par seconde environ.
const FASTEST: Duration = Duration::from_millis(66);
/// Numéro d'image kitty réservé à l'animation (les autres sont tirés au sort).
const IMAGE_ID: u32 = 0x5D47_4946;
/// Largeur maximale transmise, en pixels ; le terminal agrandit.
const MAX_WIDTH: u32 = 480;

/// Une image prête à afficher, ou `None` : l'animation est finie.
pub struct Frame {
    pub player: u64,
    pub image: Option<Protocol>,
}

/// Où envoyer les images (la boucle principale) ; faux si elle est partie.
pub type Sink = Arc<dyn Fn(Frame) -> bool + Send + Sync>;

/// Animation en cours. L'abandonner arrête son fil.
pub struct Player {
    pub id: u64,
    /// Image fixe remplacée, et taille en cellules de sa place.
    pub preview: String,
    pub area: (u16, u16),
    pub frame: Option<Protocol>,
    stop: Arc<AtomicBool>,
    /// Une image envoyée n'est pas encore affichée : ne pas en empiler d'autres.
    busy: Arc<AtomicBool>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Player {
    #[allow(clippy::too_many_arguments)]
    /// `cells` : taille affichée ; `font` : taille d'une cellule en pixels.
    pub fn start(
        id: u64,
        file: PathBuf,
        preview: String,
        area: (u16, u16),
        cells: Size,
        font: (u16, u16),
        compress: bool,
        sink: Sink,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(false));
        let (stopped, waiting) = (Arc::clone(&stop), Arc::clone(&busy));
        std::thread::spawn(move || {
            let canvas = canvas(cells, font);
            let end = Instant::now() + PLAY;
            let mut due = Instant::now();
            // Un tour par lecture complète du GIF.
            while let Some(frames) = open(&file) {
                let mut count = 0;
                for frame in frames.map_while(Result::ok) {
                    count += 1;
                    let delay = pace(Duration::from(frame.delay()));
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    due = due.max(Instant::now()) + delay;
                    if stopped.load(Ordering::Relaxed) {
                        return;
                    }
                    if Instant::now() > end {
                        break;
                    }
                    if waiting.load(Ordering::Relaxed) {
                        continue;
                    }
                    let picture = fit(frame.into_buffer(), canvas);
                    let Ok(kitty) = Kitty::new(picture, cells, IMAGE_ID, false, compress, false)
                    else {
                        break;
                    };
                    waiting.store(true, Ordering::Relaxed);
                    let image = Some(Protocol::Kitty(kitty));
                    if !sink(Frame { player: id, image }) {
                        return;
                    }
                }
                // Illisible, une seule image, ou temps écoulé.
                if count < 2 || Instant::now() > end {
                    break;
                }
            }
            sink(Frame {
                player: id,
                image: None,
            });
        });
        Self {
            id,
            preview,
            area,
            frame: None,
            stop,
            busy,
        }
    }

    /// Reçoit une image de son fil.
    pub fn receive(&mut self, image: Option<Protocol>) {
        self.frame = image;
        self.busy.store(false, Ordering::Relaxed);
    }
}

fn open(file: &PathBuf) -> Option<image::Frames<'static>> {
    let mut decoder = GifDecoder::new(BufReader::new(File::open(file).ok()?)).ok()?;
    // Fichier venu d'ailleurs : ne pas le laisser réserver toute la mémoire.
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    decoder.set_limits(limits).ok()?;
    Some(decoder.into_frames())
}

/// Comme les navigateurs : un délai absent ou minuscule vaut 100 ms.
fn pace(delay: Duration) -> Duration {
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay.max(FASTEST)
    }
}

/// Taille en pixels de la place, réduite si elle est large.
fn canvas(cells: Size, font: (u16, u16)) -> (u32, u32) {
    let w = (u32::from(cells.width) * u32::from(font.0)).max(1);
    let h = (u32::from(cells.height) * u32::from(font.1)).max(1);
    if w > MAX_WIDTH {
        (MAX_WIDTH, (h * MAX_WIDTH / w).max(1))
    } else {
        (w, h)
    }
}

/// Met l'image à l'échelle sans la déformer, en haut à gauche de sa place.
fn fit(image: RgbaImage, (w, h): (u32, u32)) -> DynamicImage {
    let scaled = DynamicImage::ImageRgba8(image).thumbnail(w, h);
    let mut out = RgbaImage::new(w, h);
    imageops::overlay(&mut out, &scaled.to_rgba8(), 0, 0);
    DynamicImage::ImageRgba8(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::mpsc;

    /// GIF fictif de `n` images unies, 70 ms chacune.
    pub fn sample(name: &str, n: u8) -> PathBuf {
        let path = std::env::temp_dir().join(format!("mx-{name}-{}.gif", std::process::id()));
        let mut encoder = image::codecs::gif::GifEncoder::new(File::create(&path).unwrap());
        for i in 0..n {
            let color = image::Rgba([i * 40, 90, 200, 255]);
            encoder
                .encode_frame(image::Frame::from_parts(
                    RgbaImage::from_pixel(64, 48, color),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(70, 1),
                ))
                .unwrap();
        }
        path
    }

    fn play(file: &std::path::Path) -> (Player, mpsc::Receiver<Frame>) {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let sink: Sink = Arc::new(move |f| tx.lock().unwrap().send(f).is_ok());
        let cells = Size::new(16, 6);
        let player = Player::start(
            1,
            file.into(),
            String::new(),
            (16, 6),
            cells,
            (8, 16),
            true,
            sink,
        );
        (player, rx)
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn boucle_une_image_a_la_fois_puis_s_arrete() {
        let file = sample("boucle", 3);
        let (mut player, rx) = play(&file);
        // Plus d'images que le GIF n'en a : il recommence.
        for _ in 0..5 {
            let frame = rx.recv_timeout(WAIT).unwrap();
            assert!(frame.image.is_some());
            // Tant qu'elle n'est pas affichée, rien ne s'empile.
            assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
            player.receive(frame.image);
        }
        drop(player);
        // Le fil se termine et ferme le canal (une image déjà partie peut rester).
        while let Ok(frame) = rx.recv_timeout(WAIT) {
            assert!(frame.image.is_some());
        }
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn image_unique_ou_fichier_illisible() {
        let file = sample("seule", 1);
        let (mut player, rx) = play(&file);
        player.receive(rx.recv_timeout(WAIT).unwrap().image);
        assert!(rx.recv_timeout(WAIT).unwrap().image.is_none());
        std::fs::write(&file, b"pas un gif").unwrap();
        let (_player, rx) = play(&file);
        assert!(rx.recv_timeout(WAIT).unwrap().image.is_none());
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn rythme_et_taille() {
        assert_eq!(pace(Duration::ZERO), Duration::from_millis(100));
        assert_eq!(pace(Duration::from_millis(20)), FASTEST);
        assert_eq!(pace(Duration::from_millis(500)), Duration::from_millis(500));
        assert_eq!(canvas(Size::new(48, 14), (20, 40)), (480, 280));
        let out = fit(RgbaImage::new(100, 100), (200, 80));
        assert_eq!((out.width(), out.height()), (200, 80));
    }
}
