use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;

use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use image::{DynamicImage, GenericImageView, ImageFormat, ImageReader, Limits};
use jpeg_decoder::{CodingProcess, Decoder, PixelFormat};

const THUMBNAIL: u32 = 72;
const CARD: u32 = 192;
const CARD_LIMIT: usize = 32;
const COVER: u32 = 512;

const MAX_BYTES: u64 = 32 * 1024 * 1024;

fn scaled_jpeg(
    reader: impl std::io::Read,
    size: u32,
) -> Result<DynamicImage, Box<dyn std::error::Error>> {
    let mut decoder = Decoder::new(reader);
    decoder.set_max_decoding_buffer_size(MAX_BYTES as usize);
    decoder.read_info()?;
    let info = decoder.info().ok_or("JPEG sem dimensões")?;
    if info.width > 8192
        || info.height > 8192
        || (info.coding_process != CodingProcess::DctSequential
            && u64::from(info.width) * u64::from(info.height) > MAX_BYTES / 6)
    {
        return Err("JPEG excede o limite de memória".into());
    }
    // Reduz na transformada JPEG antes de alocar a imagem RGB.
    let (w, h) = decoder.scale(size as u16, size as u16)?;
    let bytes = decoder.decode()?;
    let (w, h) = (u32::from(w), u32::from(h));
    match info.pixel_format {
        PixelFormat::RGB24 => Ok(image::RgbImage::from_raw(w, h, bytes)
            .ok_or("RGB inválido")?
            .into()),
        PixelFormat::L8 => Ok(image::GrayImage::from_raw(w, h, bytes)
            .ok_or("cinza inválido")?
            .into()),
        _ => Err("formato de cor JPEG indisponível".into()),
    }
}

fn decode(path: &Path, size: u32) -> Result<ColorImage, Box<dyn std::error::Error>> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let source = if reader.format() == Some(ImageFormat::Jpeg) {
        scaled_jpeg(reader.into_inner(), size)?
    } else {
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(MAX_BYTES);
        reader.limits(limits);
        reader.decode()?
    };
    let side = source.width().min(source.height());
    let view = source.view(
        (source.width() - side) / 2,
        (source.height() - side) / 2,
        side,
        side,
    );
    let image = image::imageops::thumbnail(&*view, size, size);
    Ok(ColorImage::from_rgba_unmultiplied(
        [size as usize; 2],
        &image,
    ))
}

type Key = (PathBuf, u32);

struct Entry {
    texture: Option<TextureHandle>,
    last_used: u64,
    retry_at: Option<std::time::Instant>,
}

pub struct Artwork {
    requests: SyncSender<Key>,
    results: Receiver<(Key, Option<ColorImage>)>,
    pending: HashSet<Key>,
    thumbnails: HashMap<PathBuf, Entry>,
    card_calls: usize,
    cards: HashMap<PathBuf, Entry>,
    covers: HashMap<PathBuf, Entry>,
}

impl Artwork {
    #[cfg(test)]
    pub fn new(ctx: Context) -> std::io::Result<Self> {
        Self::with_library(ctx, None)
    }

    pub fn with_library(
        ctx: Context,
        config: Option<spotibee_core::AppConfig>,
    ) -> std::io::Result<Self> {
        let (requests, input) = mpsc::sync_channel::<Key>(8);
        let (output, results) = mpsc::channel();
        thread::Builder::new()
            .name("spotibee-artwork".into())
            .spawn(move || {
                let library=config.and_then(|c|spotibee_core::LibraryService::open(&c)
                    .inspect_err(|e|tracing::warn!(error=%e,"Reparo indisponível")).ok());
                for key in input {
                    let load=|| -> Result<ColorImage,Box<dyn std::error::Error>> {
                        if let Some(lib)=&library && !lib.ensure_cover(&key.0)? {
                            return Err("Fonte de capa indisponível".into());
                        }
                        decode(&key.0,key.1)
                    };
                    let image = match load() {
                        Ok(image) => Some(image),
                        Err(err) => {
                            tracing::warn!(path = %key.0.display(), error = %err, "falha ao carregar capa");
                            None
                        }
                    };
                    if output.send((key, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            requests,
            results,
            pending: HashSet::new(),
            thumbnails: HashMap::new(),
            card_calls: 0,
            cards: HashMap::new(),
            covers: HashMap::new(),
        })
    }

    pub fn poll(&mut self, ctx: &Context) {
        self.card_calls = 0;
        while let Ok((key, image)) = self.results.try_recv() {
            self.pending.remove(&key);
            let (path, size) = key;
            let (cache, capacity) = if size == COVER {
                (&mut self.covers, 2)
            } else if size == CARD {
                (&mut self.cards, CARD_LIMIT)
            } else {
                (&mut self.thumbnails, 96)
            };
            if cache.len() >= capacity
                && let Some((old, _)) = cache.iter().min_by_key(|(_, e)| e.last_used)
            {
                cache.remove(&old.clone());
            }
            let texture = image.map(|img| ctx.load_texture("artwork", img, TextureOptions::LINEAR));
            cache.insert(
                path,
                Entry {
                    retry_at: texture
                        .is_none()
                        .then(|| std::time::Instant::now() + std::time::Duration::from_secs(30)),
                    texture,
                    last_used: ctx.cumulative_frame_nr(),
                },
            );
        }
    }

    pub fn retry_failures(&mut self) {
        self.thumbnails.retain(|_, entry| entry.texture.is_some());
        self.cards.retain(|_, entry| entry.texture.is_some());
        self.covers.retain(|_, entry| entry.texture.is_some());
    }

    pub fn texture(&mut self, ctx: &Context, path: &Path, width: f32) -> Option<TextureId> {
        let (cache, size) = if width > 192. {
            (&mut self.covers, COVER)
        } else if width > 72. && self.card_calls < CARD_LIMIT {
            self.card_calls += 1;
            (&mut self.cards, CARD)
        } else {
            (&mut self.thumbnails, THUMBNAIL)
        };
        if let Some(entry) = cache.get_mut(path) {
            entry.last_used = ctx.cumulative_frame_nr();
            if let Some(retry_at) = entry.retry_at {
                if let Some(delay) = retry_at.checked_duration_since(std::time::Instant::now()) {
                    ctx.request_repaint_after(delay);
                    return None;
                }
                cache.remove(path);
            } else {
                return entry.texture.as_ref().map(TextureHandle::id);
            }
        }
        let key = (path.to_owned(), size);
        if !self.pending.contains(&key) && self.requests.try_send(key.clone()).is_ok() {
            self.pending.insert(key);
        }
        None
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cards_usam_cache_separado_e_limitado() {
        let ctx = Context::default();
        let mut art = Artwork::new(ctx.clone()).unwrap();
        let (tx, rx) = mpsc::channel();
        art.results = rx;
        for i in 0..48 {
            tx.send(((PathBuf::from(i.to_string()), CARD), None))
                .unwrap();
        }
        art.poll(&ctx);
        assert_eq!(art.cards.len(), CARD_LIMIT);
        assert!(art.covers.is_empty() && art.thumbnails.is_empty());
        assert_eq!(CARD_LIMIT * CARD as usize * CARD as usize * 4, 4718592);
        art.retry_failures();
        assert!(art.cards.is_empty());
    }

    #[test]
    fn jpeg_reduzido_antes_do_recorte() {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&image::RgbImage::new(1024, 800))
            .unwrap();
        let reduced = scaled_jpeg(bytes.as_slice(), THUMBNAIL).unwrap();
        assert_eq!(reduced.dimensions(), (128, 100));
    }

    #[test]
    fn nova_importacao_permite_tentar_capa_com_erro_novamente() {
        let ctx = Context::default();
        let mut art = Artwork::new(ctx.clone()).unwrap();
        let path = Path::new("capa.jpg");
        for cache in [&mut art.covers, &mut art.thumbnails] {
            cache.insert(
                path.into(),
                Entry {
                    texture: None,
                    last_used: 0,
                    retry_at: Some(std::time::Instant::now() + std::time::Duration::from_secs(60)),
                },
            );
        }
        art.retry_failures();
        assert!(art.covers.is_empty() && art.thumbnails.is_empty());
    }

    #[test]
    fn reduz_capa_e_rejeita_arquivo_corrompido() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cover.png");
        image::RgbImage::new(300, 200).save(&path).unwrap();
        assert_eq!(decode(&path, THUMBNAIL).unwrap().resolution(), [72, 72]);
        std::fs::write(&path, b"invalid").unwrap();
        assert!(decode(&path, COVER).is_err());
    }
}
