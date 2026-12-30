use cpal::{
    Device, SampleFormat, StreamConfig,
    traits::{DeviceTrait, HostTrait},
};

use crate::{Result, SpotibeeError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputFormat {
    pub channels: u16,
    pub min_rate: u32,
    pub max_rate: u32,
    pub sample_type: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    pub system_default: bool,
    pub reconnectable: bool,
    pub formats: Vec<OutputFormat>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputStatus {
    pub selected: Option<String>,
    pub active: Option<OutputDevice>,
    pub rate: u32,
    pub channels: u16,
    pub sample_type: String,
}

fn key(native: &str) -> String {
    blake3::hash(native.as_bytes()).to_hex()[..24].to_string()
}

fn identity(device: &Device) -> Result<String> {
    device
        .id()
        .map(|id| key(&id.to_string()))
        .map_err(|e| SpotibeeError::Audio(format!("saída sem identidade confiável: {e}")))
}

fn unique<T>(items: impl IntoIterator<Item = (String, T)>, wanted: &str) -> Result<T> {
    let mut matches = items.into_iter().filter(|(id, _)| id == wanted);
    let Some((_, device)) = matches.next() else {
        return Err(SpotibeeError::Audio(
            "saída indisponível, liste e selecione novamente".into(),
        ));
    };
    if matches.next().is_some() {
        return Err(SpotibeeError::Audio("identidade de saída ambígua".into()));
    }
    Ok(device)
}

fn capabilities(device: &Device) -> Vec<OutputFormat> {
    let mut formats = Vec::new();
    if let Ok(ranges) = device.supported_output_configs() {
        for r in ranges {
            if matches!(r.channels(), 1 | 2)
                && matches!(
                    r.sample_format(),
                    SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
                )
            {
                formats.push(OutputFormat {
                    channels: r.channels(),
                    min_rate: r.min_sample_rate(),
                    max_rate: r.max_sample_rate(),
                    sample_type: r.sample_format().to_string(),
                });
            }
        }
    }
    if formats.is_empty()
        && let Ok(c) = device.default_output_config()
    {
        formats.push(OutputFormat {
            channels: c.channels(),
            min_rate: c.sample_rate(),
            max_rate: c.sample_rate(),
            sample_type: c.sample_format().to_string(),
        });
    }
    formats.retain_mut(|f| {
        f.min_rate = f.min_rate.max(1000);
        f.max_rate = f.max_rate.min(768000);
        f.min_rate <= f.max_rate
            && matches!(f.channels, 1 | 2)
            && matches!(f.sample_type.as_str(), "f32" | "i16" | "u16")
    });
    formats
}

fn describe(id: String, device: &Device, default: Option<&str>) -> OutputDevice {
    let name = device
        .description()
        .map(|d| d.name().to_owned())
        .unwrap_or_else(|_| "Saída".into());
    OutputDevice {
        system_default: default == Some(&id),
        reconnectable: device.id().is_ok_and(|id| {
            // ALSA default, pulse, pipewire e índices numéricos podem mudar de alvo.
            cfg!(target_os = "windows")
                || (cfg!(target_os = "linux")
                    && (id.1.starts_with("hw:CARD=") || id.1.starts_with("plughw:CARD=")))
        }),
        name,
        id,
        formats: capabilities(device),
    }
}

fn enumerate(host: &cpal::Host) -> Result<Vec<(String, Device)>> {
    let mut devices: Vec<_> = host
        .output_devices()
        .map_err(|err| SpotibeeError::Audio(format!("erro ao listar saídas: {err}")))?
        .filter_map(|d| identity(&d).ok().map(|id| (id, d)))
        .collect();
    if let Some(default) = host.default_output_device()
        && let Ok(id) = identity(&default)
        && !devices.iter().any(|(other, _)| *other == id)
    {
        devices.push((id, default));
    }
    Ok(devices)
}

pub(super) fn list() -> Result<Vec<OutputDevice>> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| identity(&d).ok());
    Ok(enumerate(&host)?
        .into_iter()
        .map(|(id, d)| describe(id, &d, default.as_deref()))
        .collect())
}

pub(super) fn resolve(selected: Option<&str>) -> Result<(Device, OutputDevice)> {
    let host = cpal::default_host();
    let device = match selected {
        None => host
            .default_output_device()
            .ok_or_else(|| SpotibeeError::Audio("nenhuma saída padrão".into()))?,
        Some(id) => unique(enumerate(&host)?, id)?,
    };
    let id = identity(&device)?;
    if selected.is_some_and(|wanted| wanted != id) {
        return Err(SpotibeeError::Audio("identidade da saída mudou".into()));
    }
    let default = host.default_output_device().and_then(|d| identity(&d).ok());
    let info = describe(id, &device, default.as_deref());
    Ok((device, info))
}

pub(super) fn config(formats: &[OutputFormat], rate: u32) -> Result<(StreamConfig, SampleFormat)> {
    formats
        .iter()
        .filter_map(|f| {
            if !(1..=2).contains(&f.channels) {
                return None;
            }
            let format = match f.sample_type.as_str() {
                "f32" => SampleFormat::F32,
                "i16" => SampleFormat::I16,
                "u16" => SampleFormat::U16,
                _ => return None,
            };
            let min = f.min_rate.max(1000);
            let max = f.max_rate.min(768000);
            if max < min {
                return None;
            }
            let sample_rate = rate.clamp(min, max);
            let priority = (
                sample_rate.abs_diff(rate),
                f.channels != 2,
                format != SampleFormat::F32,
            );
            Some((
                priority,
                StreamConfig {
                    channels: f.channels,
                    sample_rate,
                    buffer_size: cpal::BufferSize::Default,
                },
                format,
            ))
        })
        .min_by_key(|v| v.0)
        .map(|(_, cfg, fmt)| (cfg, fmt))
        .ok_or_else(|| SpotibeeError::Audio("saída sem formato compatível".into()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn nomes_iguais_ordem_diferente_e_selecao_vencida() {
        let a = key("native-a");
        let b = key("native-b");
        let mut items = vec![(a.clone(), ("USB Audio", 1)), (b.clone(), ("USB Audio", 2))];
        assert_eq!(unique(items.clone(), &a).unwrap().1, 1);
        items.reverse();
        assert_eq!(unique(items.clone(), &b).unwrap().1, 2);
        items.pop();
        assert!(unique(items.clone(), &a).is_err());
        items.push((b.clone(), ("USB Audio", 3)));
        assert!(unique(items, &b).is_err());
        assert!(unique(Vec::<(String, ())>::new(), &b).is_err());
    }

    #[test]
    fn taxa_nativa_mono_alternativa_e_incompatibilidade() {
        let format = |channels, rate, kind: SampleFormat| OutputFormat {
            channels,
            min_rate: rate,
            max_rate: rate,
            sample_type: kind.to_string(),
        };
        let mut formats = vec![
            format(2, 44100, SampleFormat::F32),
            format(1, 48000, SampleFormat::U16),
        ];
        assert_eq!(config(&formats, 48000).unwrap().0.channels, 1);
        formats.push(format(2, 48000, SampleFormat::I16));
        assert_eq!(config(&formats, 48000).unwrap().1, SampleFormat::I16);
        formats.push(format(2, 48000, SampleFormat::F32));
        assert_eq!(config(&formats, 48000).unwrap().1, SampleFormat::F32);
        assert_eq!(config(&formats[..1], 96000).unwrap().0.sample_rate, 44100);
        assert!(config(&[format(2, 48000, SampleFormat::I32)], 48000).is_err());
        assert!(config(&[], 48000).is_err());
    }
}
