pub mod artwork;
pub mod hash;

use std::collections::HashSet;
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::FileType;
use lofty::prelude::{Accessor, AudioFile, ItemKey, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::Tag;

use crate::audio::AudioDecoder;
use crate::db::library_repo::{ArtistEntryInput, ScannedTrackInput};
use crate::error::{Result, SpotibeeError};
use crate::metadata::artwork::FolderArtwork;
use crate::model::{ArtistRole, AudioProperties, ExtraTag, ReplayGain};

const SUPPORTED_EXTENSIONS: &[&str] = &["mp3", "flac", "ogg", "wav", "m4a", "aac"];

/// Verifica se a extensão do arquivo corresponde a um dos formatos suportados na Fase 1.
pub fn is_supported_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Lê metadados, propriedades técnicas de áudio, ReplayGain e capa de um arquivo local.
pub fn extract_track_metadata(
    path: &Path,
    file_size: i64,
    mtime_ns: i64,
    content_hash: String,
    artwork_cache_dir: &Path,
) -> Result<ScannedTrackInput> {
    extract_with_folder_artwork(
        path,
        file_size,
        mtime_ns,
        content_hash,
        artwork_cache_dir,
        &mut FolderArtwork::default(),
    )
}

pub(crate) fn extract_with_folder_artwork(
    path: &Path,
    file_size: i64,
    mtime_ns: i64,
    content_hash: String,
    artwork_cache_dir: &Path,
    folder: &mut FolderArtwork,
) -> Result<ScannedTrackInput> {
    let metadata_error = |err: lofty::error::LoftyError| SpotibeeError::Metadata {
        path: path.to_path_buf(),
        reason: err.to_string(),
    };
    let probe = Probe::open(path).map_err(metadata_error)?;
    let is_adts = probe.file_type() == Some(FileType::Aac);
    let (tagged_file, fallback) = match probe.read() {
        Ok(file) => (file, None),
        Err(err) if is_adts => {
            // O cálculo de bitrate do Lofty pode confundir bytes do conteúdo
            // com sincronismo ADTS. Preserva as tags e valida o áudio com Symphonia.
            let spec = AudioDecoder::probe_aac(path).map_err(|_| metadata_error(err))?;
            let file = Probe::open(path)
                .map_err(metadata_error)?
                .options(ParseOptions::new().read_properties(false))
                .read()
                .map_err(metadata_error)?;
            (file, Some(spec))
        }
        Err(err) => return Err(metadata_error(err)),
    };

    let properties = tagged_file.properties();
    let codec = codec_name(tagged_file.file_type(), path);
    let audio = if let Some(spec) = fallback {
        AudioProperties {
            duration_ms: spec.duration_ms,
            sample_rate: Some(spec.sample_rate),
            channels: Some(spec.channels),
            bit_depth: None,
            bitrate_kbps: u64::try_from(file_size)
                .ok()
                .and_then(|bytes| bytes.checked_mul(8)?.checked_div(spec.duration_ms))
                .and_then(|rate| u32::try_from(rate).ok()),
            codec,
        }
    } else {
        AudioProperties {
            duration_ms: u64::try_from(properties.duration().as_millis()).unwrap_or(u64::MAX),
            sample_rate: properties.sample_rate(),
            channels: properties.channels().map(u16::from),
            bit_depth: properties.bit_depth().map(u16::from),
            bitrate_kbps: properties.audio_bitrate(),
            codec,
        }
    };

    let tag = tagged_file
        .primary_tag()
        .or_else(|| tagged_file.first_tag());

    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Faixa sem título")
        .to_string();

    let title = tag
        .and_then(|t| t.title().map(|s| s.into_owned()))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_title);

    let sort_title = tag
        .and_then(|t| t.get_string(&ItemKey::TrackTitleSortOrder))
        .map(str::to_string);
    let album = tag
        .and_then(|t| t.album().map(|s| s.into_owned()))
        .filter(|s| !s.trim().is_empty());
    let sort_album = tag
        .and_then(|t| t.get_string(&ItemKey::AlbumTitleSortOrder))
        .map(str::to_string);
    let album_artist = tag
        .and_then(|t| t.get_string(&ItemKey::AlbumArtist))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let track_number = tag.and_then(Accessor::track);
    let track_total = tag.and_then(Accessor::track_total);
    let disc_number = tag.and_then(Accessor::disk).unwrap_or(1).max(1);
    let disc_total = tag.and_then(Accessor::disk_total);
    let year = tag
        .and_then(Accessor::year)
        .and_then(|y| i32::try_from(y).ok());
    let release_date = tag
        .and_then(|t| {
            t.get_string(&ItemKey::RecordingDate)
                .or_else(|| t.get_string(&ItemKey::OriginalReleaseDate))
        })
        .map(str::to_string);

    let artists = tag.map(extract_artists).unwrap_or_default();
    let genres = tag.map(extract_genres).unwrap_or_default();
    let extra_tags = tag.map(extract_extra_tags).unwrap_or_default();
    let replay_gain = tag.map(extract_replay_gain).unwrap_or_default();

    let embedded_pictures = tag.map(Tag::pictures).unwrap_or(&[]);
    let (artwork, artwork_embedded) = folder.resolve(path, embedded_pictures, artwork_cache_dir)?;

    Ok(ScannedTrackInput {
        path: path.to_path_buf(),
        file_size,
        mtime_ns,
        content_hash,
        title,
        sort_title,
        album,
        sort_album,
        album_artist,
        track_number,
        track_total,
        disc_number,
        disc_total,
        year,
        release_date,
        artists,
        genres,
        extra_tags,
        artwork,
        artwork_embedded,
        audio,
        replay_gain,
    })
}

fn extract_artists(tag: &Tag) -> Vec<ArtistEntryInput> {
    let mut result = Vec::new();
    let mut seen: HashSet<(String, ArtistRole)> = HashSet::new();

    collect_role_values(
        tag,
        &ItemKey::TrackArtist,
        ArtistRole::Artist,
        &mut seen,
        &mut result,
    );
    collect_role_values(
        tag,
        &ItemKey::AlbumArtist,
        ArtistRole::AlbumArtist,
        &mut seen,
        &mut result,
    );
    collect_role_values(
        tag,
        &ItemKey::Composer,
        ArtistRole::Composer,
        &mut seen,
        &mut result,
    );

    result
}

fn collect_role_values(
    tag: &Tag,
    key: &ItemKey,
    role: ArtistRole,
    seen: &mut HashSet<(String, ArtistRole)>,
    out: &mut Vec<ArtistEntryInput>,
) {
    for raw in tag.get_strings(key) {
        for part in split_multi_value(raw) {
            let dedup_key = (part.to_lowercase(), role);
            if seen.insert(dedup_key) {
                out.push(ArtistEntryInput { name: part, role });
            }
        }
    }
}

fn extract_genres(tag: &Tag) -> Vec<String> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for raw in tag.get_strings(&ItemKey::Genre) {
        for part in split_multi_value(raw) {
            if seen.insert(part.to_lowercase()) {
                result.push(part);
            }
        }
    }
    result
}

fn extract_extra_tags(tag: &Tag) -> Vec<ExtraTag> {
    const EXTRA_KEYS: &[(&str, ItemKey)] = &[
        ("comment", ItemKey::Comment),
        ("mood", ItemKey::Mood),
        ("label", ItemKey::Label),
        ("grouping", ItemKey::ContentGroup),
        ("isrc", ItemKey::Isrc),
        ("initial_key", ItemKey::InitialKey),
        ("bpm", ItemKey::Bpm),
    ];

    let mut extras = Vec::new();
    for (label, key) in EXTRA_KEYS {
        for val in tag.get_strings(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                extras.push(ExtraTag {
                    key: (*label).to_string(),
                    value: trimmed.to_string(),
                });
            }
        }
    }
    extras
}

fn extract_replay_gain(tag: &Tag) -> ReplayGain {
    ReplayGain {
        track_gain_db: parse_rg_db(tag.get_string(&ItemKey::ReplayGainTrackGain)),
        album_gain_db: parse_rg_db(tag.get_string(&ItemKey::ReplayGainAlbumGain)),
        track_peak: parse_rg_peak(tag.get_string(&ItemKey::ReplayGainTrackPeak)),
        album_peak: parse_rg_peak(tag.get_string(&ItemKey::ReplayGainAlbumPeak)),
    }
}

fn parse_rg_db(raw: Option<&str>) -> Option<f64> {
    let s = raw?.trim();
    let cleaned = s
        .split_at_checked(s.len().saturating_sub(2))
        .filter(|(_, unit)| unit.eq_ignore_ascii_case("db"))
        .map_or(s, |(n, _)| n.trim_end());
    parse_gain_value(cleaned, false)
}

fn parse_rg_peak(raw: Option<&str>) -> Option<f64> {
    parse_gain_value(raw?.trim(), true)
}

fn parse_gain_value(value: &str, peak: bool) -> Option<f64> {
    let number = value.parse::<f64>().ok().filter(|&n| {
        if peak {
            crate::audio::gain::valid_peak(n)
        } else {
            crate::audio::gain::valid_db(n)
        }
    });
    if number.is_none() {
        tracing::debug!(peak, "valor ReplayGain ausente ou inválido");
    }
    number
}

fn split_multi_value(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn codec_name(file_type: FileType, path: &Path) -> String {
    match file_type {
        FileType::Mpeg => "mp3".to_string(),
        FileType::Flac => "flac".to_string(),
        FileType::Vorbis => "vorbis".to_string(),
        FileType::Wav => "wav".to_string(),
        FileType::Mp4 => "aac".to_string(),
        FileType::Aac => "aac".to_string(),
        _ => path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| "unknown".to_string()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn adts_com_falso_sincronismo_preserva_audio_e_rejeita_arquivo_invalido() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("teste.aac");
        // Quadro AAC-LC de silêncio com bytes de preenchimento após o fim dos dados.
        let frame = [
            0xff, 0xf1, 0x50, 0x80, 0x02, 0x9f, 0xfc, 0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c, 0xff,
            0xf1, 0x3c, 0, 0, 0, 0,
        ];
        let data = frame.repeat(48);
        std::fs::write(&path, &data).unwrap();
        let read =
            || extract_track_metadata(&path, data.len() as i64, 0, String::new(), dir.path());
        let track = read().unwrap();
        assert_eq!(track.audio.channels, Some(2));
        assert_eq!(track.audio.sample_rate, Some(44_100));
        assert!(track.audio.duration_ms > 1_000);
        std::fs::write(&path, b"invalid").unwrap();
        assert!(read().is_err());
    }

    #[test]
    fn valida_extensoes_suportadas() {
        assert!(is_supported_audio_file(Path::new("song.mp3")));
        assert!(is_supported_audio_file(Path::new("song.FLAC")));
        assert!(is_supported_audio_file(Path::new("song.ogg")));
        assert!(is_supported_audio_file(Path::new("song.wav")));
        assert!(is_supported_audio_file(Path::new("song.m4a")));
        assert!(is_supported_audio_file(Path::new("song.aac")));
        assert!(!is_supported_audio_file(Path::new("cover.jpg")));
        assert!(!is_supported_audio_file(Path::new("notes.txt")));
    }

    #[test]
    fn parseia_replaygain_db_e_peak() {
        assert_eq!(parse_rg_db(Some("-6.42 dB")), Some(-6.42));
        assert_eq!(parse_rg_db(Some("+1.25db")), Some(1.25));
        assert_eq!(parse_rg_peak(Some("0.988123")), Some(0.988123));
        assert_eq!(parse_rg_db(Some("invalid")), None);
    }

    #[test]
    fn r06_ignora_ganho_nao_finito_e_pico_invalido() {
        for value in ["NaN", "inf", "-inf", "1e309"] {
            assert_eq!(parse_rg_db(Some(value)), None);
            assert_eq!(parse_rg_peak(Some(value)), None);
        }
        for value in ["0", "-1"] {
            assert_eq!(parse_rg_peak(Some(value)), None);
        }
        assert_eq!(parse_rg_db(Some("-4.0 dB")), Some(-4.));
    }

    #[test]
    fn replaygain_exige_sufixo_unico_e_fator_representavel() {
        for raw in [
            "1dBdB",
            "1dbdB",
            "1 dB +1",
            "",
            "-10000 dB",
            "+999 dB",
            "-1e107",
        ] {
            assert_eq!(parse_rg_db(Some(raw)), None, "{raw}");
        }
        assert_eq!(parse_rg_db(Some("  +0 Db ")), Some(0.));
        assert_eq!(parse_rg_peak(Some("1.2")), Some(1.2));
    }
}
