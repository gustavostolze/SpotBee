use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use lofty::picture::{MimeType, Picture, PictureType};
use tracing::debug;

use crate::db::library_repo::ArtworkRecordInput;
use crate::error::{Result, SpotibeeError};
use crate::metadata::hash::hash_bytes;

pub(crate) const EXTERNAL_COVER_NAMES: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "cover.webp",
    "folder.jpg",
    "folder.jpeg",
    "folder.png",
    "folder.webp",
    "front.jpg",
    "front.jpeg",
    "front.png",
    "front.webp",
    "Cover.jpg",
    "Folder.jpg",
    "Front.jpg",
];

/// Mantém apenas a última pasta visitada para evitar reler a capa por faixa.
#[derive(Default)]
pub(crate) struct FolderArtwork {
    directory: Option<PathBuf>,
    artwork: Option<ArtworkRecordInput>,
}

impl FolderArtwork {
    pub fn external(
        &mut self,
        path: &Path,
        cache_dir: &Path,
    ) -> Result<Option<&ArtworkRecordInput>> {
        let Some(parent) = path.parent() else {
            return Ok(None);
        };
        if self.directory.as_deref() != Some(parent) {
            self.artwork = read_external(parent, cache_dir)?;
            self.directory = Some(parent.to_path_buf());
        }
        Ok(self.artwork.as_ref())
    }

    pub fn resolve(
        &mut self,
        path: &Path,
        pictures: &[Picture],
        cache_dir: &Path,
    ) -> Result<(Option<ArtworkRecordInput>, bool)> {
        if let Some(pic) = select_best_picture(pictures).filter(|pic| !pic.data().is_empty()) {
            let bytes = pic.data();
            let (mime, ext) = mime_and_ext_from_lofty(pic.mime_type(), bytes);
            match store_in_cache(bytes, mime, ext, cache_dir) {
                Ok(art) => return Ok((Some(art), true)),
                Err(SpotibeeError::InvalidInput(reason)) => {
                    tracing::warn!(%reason,"Capa embutida ignorada")
                }
                Err(e) => return Err(e),
            }
        }
        Ok((self.external(path, cache_dir)?.cloned(), false))
    }
}

fn read_external(parent: &Path, cache_dir: &Path) -> Result<Option<ArtworkRecordInput>> {
    for candidate in EXTERNAL_COVER_NAMES {
        let candidate_path = parent.join(candidate);
        match fs::metadata(&candidate_path) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => continue,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err.into()),
        }
        let bytes = match read_limited(&candidate_path) {
            Ok(bytes) => bytes,
            Err(SpotibeeError::InvalidInput(reason)) => {
                tracing::warn!(%reason,"Capa externa ignorada");
                continue;
            }
            Err(e) => return Err(e),
        };
        if !bytes.is_empty() {
            let (mime, ext) = detect_mime_from_bytes_or_ext(&candidate_path, &bytes);
            match store_in_cache(&bytes, mime, ext, cache_dir) {
                Ok(art) => return Ok(Some(art)),
                Err(SpotibeeError::InvalidInput(reason)) => {
                    tracing::warn!(%reason,"Capa externa ignorada")
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(None)
}

pub fn resolve_and_cache_artwork(
    track_path: &Path,
    embedded_pictures: &[Picture],
    cache_dir: &Path,
) -> Result<Option<ArtworkRecordInput>> {
    Ok(FolderArtwork::default()
        .resolve(track_path, embedded_pictures, cache_dir)?
        .0)
}

fn select_best_picture(pictures: &[Picture]) -> Option<&Picture> {
    pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.first())
}

pub(crate) fn playlist_cover(
    bytes: &[u8],
    cache_dir: &Path,
    originals: &Path,
) -> Result<ArtworkRecordInput> {
    let (mime, ext) = sniff_image_magic(bytes);
    if ext == "img" || bytes.len() > 32 * 1024 * 1024 {
        return Err(crate::SpotibeeError::InvalidInput(
            "Capa inválida ou maior que 32 MiB".into(),
        ));
    }
    let art = store_in_cache(bytes, mime, ext, cache_dir)?;
    publish(&originals.join(&art.hash), bytes)?;
    Ok(art)
}

const MAX_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) fn read_limited(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(SpotibeeError::InvalidInput(
            "Arquivo de capa inválido ou maior que 32 MiB".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(SpotibeeError::InvalidInput("Capa maior que 32 MiB".into()));
    }
    Ok(bytes)
}

pub(crate) fn validate(bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(SpotibeeError::InvalidInput("Capa maior que 32 MiB".into()));
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_height = Some(8192);
    limits.max_image_width = Some(8192);
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|e| SpotibeeError::InvalidInput(format!("Imagem inválida ({e})")))?;
    Ok(())
}

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    if read_limited(path).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    publish_with(path, |file| file.write_all(bytes))
}

fn publish_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| SpotibeeError::InvalidInput("Caminho sem diretório".into()))?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    write(tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|err| err.error)?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) fn test_png(color: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2, 2, image::Rgb([color, 0, 0]))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn store_in_cache(
    bytes: &[u8],
    mime_type: &str,
    ext: &str,
    cache_dir: &Path,
) -> Result<ArtworkRecordInput> {
    let hash = hash_bytes(bytes);
    let prefix = &hash[..2];
    let shard_dir = cache_dir.join(prefix);
    let cache_path = shard_dir.join(format!("{hash}.{ext}"));

    if !read_limited(&cache_path).is_ok_and(|current| current == bytes) {
        validate(bytes)?;
        publish(&cache_path, bytes)?;
        debug!(path = %cache_path.display(), bytes = bytes.len(), "capa salva no cache");
    }

    Ok(ArtworkRecordInput {
        hash,
        mime_type: mime_type.to_string(),
        width: None,
        height: None,
        byte_size: bytes.len() as u64,
        cache_path,
    })
}

fn mime_and_ext_from_lofty(mime: Option<&MimeType>, bytes: &[u8]) -> (&'static str, &'static str) {
    match mime {
        Some(MimeType::Jpeg) => ("image/jpeg", "jpg"),
        Some(MimeType::Png) => ("image/png", "png"),
        Some(MimeType::Gif) => ("image/gif", "gif"),
        Some(MimeType::Bmp) => ("image/bmp", "bmp"),
        Some(MimeType::Tiff) => ("image/tiff", "tiff"),
        _ => sniff_image_magic(bytes),
    }
}

fn detect_mime_from_bytes_or_ext(path: &Path, bytes: &[u8]) -> (&'static str, &'static str) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("jpg" | "jpeg") => ("image/jpeg", "jpg"),
        Some("png") => ("image/png", "png"),
        Some("webp") => ("image/webp", "webp"),
        _ => sniff_image_magic(bytes),
    }
}

fn sniff_image_magic(bytes: &[u8]) -> (&'static str, &'static str) {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        ("image/png", "png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ("image/jpeg", "jpg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        ("image/webp", "webp")
    } else {
        ("application/octet-stream", "img")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn falhas_de_gravacao_preservam_versao_valida() {
        let tmp = tempdir().unwrap();
        let file = tmp.path().join("original");
        publish(&file, b"anterior").unwrap();
        for kind in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::StorageFull,
        ] {
            assert!(
                publish_with(&file, |f| {
                    f.write_all(b"incompleto")?;
                    Err(std::io::Error::from(kind))
                })
                .is_err()
            );
            assert_eq!(fs::read(&file).unwrap(), b"anterior");
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
        }
        fs::File::create(&file)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert!(read_limited(&file).is_err());
        assert!(validate(b"\x89PNGquebrada").is_err());
    }

    #[test]
    fn prioriza_embutida_mesmo_com_capa_externa_em_cache() {
        let dir = tempdir().unwrap();
        let cache = dir.path().join("cache");
        let track = dir.path().join("teste.mp3");
        fs::write(dir.path().join("cover.png"), test_png(1)).unwrap();
        let mut folder = FolderArtwork::default();
        let (external, embedded) = folder.resolve(&track, &[], &cache).unwrap();
        assert!(!embedded);
        let picture = Picture::new_unchecked(
            PictureType::CoverFront,
            Some(MimeType::Png),
            None,
            test_png(2),
        );
        let (internal, embedded) = folder.resolve(&track, &[picture], &cache).unwrap();
        assert!(embedded);
        assert_ne!(external.unwrap().hash, internal.unwrap().hash);
    }

    #[test]
    fn deduplica_capas_externas_no_cache_por_hash() {
        let dir = tempdir().unwrap();
        let album_dir = dir.path().join("album");
        let cache_dir = dir.path().join("cache");
        fs::create_dir_all(&album_dir).unwrap();

        let fake_png = test_png(3);
        fs::write(album_dir.join("cover.png"), fake_png).unwrap();

        let track1 = album_dir.join("01.flac");
        let track2 = album_dir.join("02.flac");

        let art1 = resolve_and_cache_artwork(&track1, &[], &cache_dir)
            .unwrap()
            .unwrap();
        let art2 = resolve_and_cache_artwork(&track2, &[], &cache_dir)
            .unwrap()
            .unwrap();

        assert_eq!(art1.hash, art2.hash);
        assert_eq!(art1.cache_path, art2.cache_path);
        assert_eq!(art1.mime_type, "image/png");
        assert!(art1.cache_path.is_file());
    }
}
