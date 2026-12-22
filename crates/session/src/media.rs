//! Avatars, aperçus et pièces jointes : téléchargement, envoi, caches locaux.

use super::*;

/// Vignettes déjà demandées (une seule fois par personne ou salon et par image).
pub(crate) static REQUESTED: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<String>>,
> = std::sync::LazyLock::new(Default::default);

/// Télécharge la vignette d'un avatar (96 px) dans le cache local, en tâche de
/// fond, puis donne son chemin au moteur.
pub(crate) fn fetch_avatar(client: Client, key: String, mxc: OwnedMxcUri, apply: Apply) {
    let request_key = format!("{key} {mxc}");
    if let Ok(mut requested) = REQUESTED.lock()
        && !requested.insert(request_key)
    {
        return;
    }
    tokio::spawn(async move {
        let Ok(dir) = cache_dir() else { return };
        let name: String = mxc
            .as_str()
            .trim_start_matches("mxc://")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = dir.join(name);
        if !path.exists() {
            let request = MediaRequestParameters {
                source: MediaSource::Plain(mxc),
                format: MediaFormat::Thumbnail(MediaThumbnailSettings::new(
                    UInt::from(96u32),
                    UInt::from(96u32),
                )),
            };
            let Ok(bytes) = client.media().get_media_content(&request, true).await else {
                return;
            };
            if write_private(&path, &bytes).is_err() {
                return;
            }
        }
        let path = path.to_string_lossy().into_owned();
        apply(Box::new(move |e| e.set_avatar(&key, &path)));
    });
}

/// Cache des vignettes : `~/Library/Caches/matrix-terminal-client/avatars`.
pub(crate) fn cache_dir() -> Result<PathBuf, String> {
    cache_subdir("avatars")
}

pub(crate) fn cache_subdir(name: &str) -> Result<PathBuf, String> {
    // Les tests n'écrivent pas dans le vrai cache.
    let base = if cfg!(test) {
        std::env::temp_dir().join("mx-cache-essai")
    } else {
        let home = std::env::var_os("HOME").ok_or("HOME absent")?;
        PathBuf::from(home).join("Library/Caches/matrix-terminal-client")
    };
    let dir = base.join(name);
    create_private_dir(&dir)?;
    Ok(dir)
}

pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    std::fs::rename(&tmp, path)
}

/// Aperçu d'une image reçue (vignette 640 px), téléchargé en arrière-plan
/// dans le cache privé ; le moteur reçoit son chemin.
pub(crate) fn fetch_preview(
    client: Client,
    room: RoomId,
    id: EventId,
    source: String,
    apply: Apply,
) {
    if let Ok(mut requested) = REQUESTED.lock()
        && !requested.insert(format!("aperçu {source}"))
    {
        return;
    }
    tokio::spawn(async move {
        let Ok(source) = serde_json::from_str::<MediaSource>(&source) else {
            return;
        };
        let Ok(dir) = cache_subdir("previews") else {
            return;
        };
        let path = dir.join(safe_name(&id.0));
        if !path.exists() {
            let request = MediaRequestParameters {
                source,
                format: MediaFormat::Thumbnail(MediaThumbnailSettings::new(
                    UInt::from(640u32),
                    UInt::from(480u32),
                )),
            };
            let Ok(bytes) = client.media().get_media_content(&request, true).await else {
                return;
            };
            if write_private(&path, &bytes).is_err() {
                return;
            }
        }
        let path = path.to_string_lossy().into_owned();
        apply(Box::new(move |e| e.set_preview(&room, &id, &path)));
    });
}

/// Taille maximale d'un GIF téléchargé pour être animé.
const MAX_GIF: u64 = 20 * 1024 * 1024;

/// Télécharge l'original d'un GIF, à côté des aperçus (mêmes droits, même purge).
pub(crate) async fn fetch_animation(
    client: Client,
    room: RoomId,
    id: EventId,
    attachment: engine::Attachment,
    apply: Apply,
) -> Result<(), String> {
    let too_big = || format!("{} est trop lourd pour être animé.", attachment.name);
    if attachment.size.is_some_and(|size| size > MAX_GIF) {
        return Err(too_big());
    }
    let path = cache_subdir("previews")?.join(format!("{}-gif", safe_name(&id.0)));
    if !path.exists() {
        let source = serde_json::from_str(&attachment.source).map_err(|e| e.to_string())?;
        let request = MediaRequestParameters {
            source,
            format: MediaFormat::File,
        };
        let bytes = client
            .media()
            .get_media_content(&request, false)
            .await
            .map_err(|e| format!("GIF non téléchargé : {e}"))?;
        if bytes.len() as u64 > MAX_GIF {
            return Err(too_big());
        }
        write_private(&path, &bytes).map_err(|e| e.to_string())?;
    }
    let path = path.to_string_lossy().into_owned();
    apply(Box::new(move |e| e.set_animation(&room, &id, &path)));
    Ok(())
}

pub(crate) fn safe_name(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Type MIME d'après l'extension du fichier envoyé.
pub(crate) fn mime_of(path: &std::path::Path) -> mime::Mime {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let text = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    };
    text.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM)
}

/// Envoie un fichier local, dans le salon ou dans le fil `root`.
pub(crate) async fn send_file(
    client: &Client,
    room: &RoomId,
    root: Option<OwnedEventId>,
    path: &str,
    txn: OwnedTransactionId,
) -> Result<OwnedEventId, SendError> {
    let room = joined(client, room).ok_or_else(|| "salon inconnu".to_owned())?;
    let path = std::path::Path::new(path);
    let data = tokio::fs::read(path)
        .await
        .map_err(|e| format!("lecture de {} : {e}", path.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fichier".to_owned());
    let mut config = AttachmentConfig::new().txn_id(txn);
    if let Some(root) = root {
        config = config.reply(Some(Reply {
            event_id: root,
            enforce_thread: EnforceThread::Threaded(ReplyWithinThread::No),
            add_mentions: AddMentions::No,
        }));
    }
    let sent = room
        .send_attachment(name, &mime_of(path), data, config)
        .await?;
    Ok(sent.event_id)
}

/// Télécharge une pièce jointe dans ~/Downloads (sans écraser) et l'ouvre.
pub(crate) async fn download(
    client: &Client,
    source: &str,
    name: &str,
    open: bool,
) -> Result<(String, bool), String> {
    let source: MediaSource = serde_json::from_str(source).map_err(|e| e.to_string())?;
    let request = MediaRequestParameters {
        source,
        format: MediaFormat::File,
    };
    let bytes = client
        .media()
        .get_media_content(&request, true)
        .await
        .map_err(|e| e.to_string())?;
    let home = std::env::var_os("HOME").ok_or("HOME absent")?;
    let dir = PathBuf::from(home).join("Downloads");
    // Nom sans chemin : un nom venu du serveur ne doit pas sortir du dossier.
    let clean = std::path::Path::new(name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .unwrap_or_else(|| "piece-jointe".to_owned());
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_owned(), format!(".{e}")),
        _ => (clean.clone(), String::new()),
    };
    let mut path = dir.join(&clean);
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(format!("{stem} ({n}){ext}"));
    }
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| e.to_string())?;
    // Marque « venu d'Internet » : macOS contrôle le fichier avant de le lancer.
    // Sans elle, on n'ouvre rien.
    let open = quarantine(&path).is_ok() && open;
    if open {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(&path)
            .spawn();
    }
    let saved = path.file_name().unwrap_or_default().to_string_lossy();
    Ok((saved.into_owned(), open))
}

/// Pose la quarantaine de macOS, comme un navigateur sur un téléchargement.
pub(crate) fn quarantine(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let value = format!("0083;{stamp:x};maTrUIx;");
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY : chaînes C terminées, et longueur exacte de `value`.
    let status = unsafe {
        libc::setxattr(
            path.as_ptr(),
            c"com.apple.quarantine".as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Durée de vie des aperçus d'images (gardés déchiffrés sur ce Mac).
pub(crate) const PREVIEW_DAYS: u64 = 30;

/// Efface les aperçus de plus de [`PREVIEW_DAYS`] jours ; ils sont
/// retéléchargés si on les revoit.
pub(crate) fn purge_previews(dir: &std::path::Path, older_than: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > older_than);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
