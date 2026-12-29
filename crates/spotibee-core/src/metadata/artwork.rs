use std::fs;
use std::path::{Path, PathBuf};

use lofty::picture::{MimeType, Picture, PictureType};
use tracing::debug;

use crate::db::library_repo::ArtworkRecordInput;
use crate::error::Result;
use crate::metadata::hash::hash_bytes;

const EXTERNAL_COVER_NAMES: &[&str] = &[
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
            return Ok((Some(store_in_cache(bytes, mime, ext, cache_dir)?), true));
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
        let bytes = fs::read(&candidate_path)?;
        if !bytes.is_empty() {
            let (mime, ext) = detect_mime_from_bytes_or_ext(&candidate_path, &bytes);
            return store_in_cache(&bytes, mime, ext, cache_dir).map(Some);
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

pub(crate) fn playlist_cover(bytes: &[u8], cache_dir: &Path) -> Result<ArtworkRecordInput> {
    let (mime, ext) = sniff_image_magic(bytes);
    if ext == "img" || bytes.len() > 32 * 1024 * 1024 {
        return Err(crate::SpotibeeError::InvalidInput(
            "Capa inválida ou maior que 32 MiB".into(),
        ));
    }
    store_in_cache(bytes, mime, ext, cache_dir)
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

    if !cache_path.exists() {
        fs::create_dir_all(&shard_dir)?;
        fs::write(&cache_path, bytes)?;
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
    fn prioriza_embutida_mesmo_com_capa_externa_em_cache() {
        let dir = tempdir().unwrap();
        let cache = dir.path().join("cache");
        let track = dir.path().join("teste.mp3");
        fs::write(dir.path().join("cover.jpg"), [0xff, 0xd8, 0xff, 1]).unwrap();
        let mut folder = FolderArtwork::default();
        let (external, embedded) = folder.resolve(&track, &[], &cache).unwrap();
        assert!(!embedded);
        let picture = Picture::new_unchecked(
            PictureType::CoverFront,
            Some(MimeType::Jpeg),
            None,
            vec![0xff, 0xd8, 0xff, 2],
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

        let fake_png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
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
