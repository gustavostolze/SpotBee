/// Conversor PCM streaming para adaptar canais e `sample_rate` entre o decodificador e o hardware `cpal`.
///
/// Usa interpolação cúbica de Catmull-Rom com histórico de 4 frames por canal para evitar artefatos
/// nas fronteiras entre pacotes e mantém custo de memória O(canais).
pub struct PcmConverter {
    src_rate: u32,
    dst_rate: u32,
    src_channels: usize,
    dst_channels: usize,
    /// Posição fracionária relativa ao frame atual no buffer acumulado de trabalho.
    frac_pos: f64,
    /// Buffer deslizante de frames já convertidos para `dst_channels` (mantém 3 frames de cauda entre chamadas).
    channel_buf: Vec<f32>,
}

impl PcmConverter {
    pub fn new(src_rate: u32, dst_rate: u32, src_channels: u16, dst_channels: u16) -> Self {
        Self {
            src_rate: src_rate.max(1),
            dst_rate: dst_rate.max(1),
            src_channels: usize::from(src_channels.max(1)),
            dst_channels: usize::from(dst_channels.max(1)),
            frac_pos: 0.0,
            channel_buf: Vec::new(),
        }
    }

    /// Reconfigura parâmetros caso o formato do fluxo mude; preserva estado se nada mudou.
    pub fn reconfigure(
        &mut self,
        src_rate: u32,
        dst_rate: u32,
        src_channels: u16,
        dst_channels: u16,
    ) {
        let sr = src_rate.max(1);
        let dr = dst_rate.max(1);
        let sc = usize::from(src_channels.max(1));
        let dc = usize::from(dst_channels.max(1));

        if self.src_rate != sr
            || self.dst_rate != dr
            || self.src_channels != sc
            || self.dst_channels != dc
        {
            self.src_rate = sr;
            self.dst_rate = dr;
            self.src_channels = sc;
            self.dst_channels = dc;
            self.reset();
        }
    }

    /// Limpa histórico interno (deve ser chamado após `seek` ou troca de faixa).
    pub fn reset(&mut self) {
        self.frac_pos = 0.0;
        self.channel_buf.clear();
    }

    /// Converte amostras interleaved `input` e escreve o resultado pronto para o hardware em `output`.
    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }

        // Fast-path: formato idêntico ao dispositivo de saída.
        if self.src_channels == self.dst_channels && self.src_rate == self.dst_rate {
            output.extend_from_slice(input);
            return;
        }

        // 1. Adaptação de canais para `dst_channels`.
        if self.src_rate == self.dst_rate {
            adapt_channels(input, self.src_channels, self.dst_channels, output);
            return;
        }

        adapt_channels(
            input,
            self.src_channels,
            self.dst_channels,
            &mut self.channel_buf,
        );

        // 2. Resampling streaming com interpolação cúbica (Catmull-Rom) mantendo 4 pontos de janela.
        let ch = self.dst_channels;
        let available_frames = self.channel_buf.len() / ch;
        if available_frames < 4 {
            return;
        }

        let step = f64::from(self.src_rate) / f64::from(self.dst_rate);
        let max_pos = (available_frames - 3) as f64;

        let estimated_out_frames = ((max_pos - self.frac_pos) / step).max(0.0) as usize + 1;
        output.reserve(estimated_out_frames * ch);

        while self.frac_pos < max_pos {
            let idx = self.frac_pos.floor() as usize;
            let t = (self.frac_pos - idx as f64) as f32;

            // Índices [idx-1, idx, idx+1, idx+2] com clamp seguro no início do stream.
            let i0 = idx.saturating_sub(1);
            let i1 = idx;
            let i2 = idx + 1;
            let i3 = idx + 2;

            for c in 0..ch {
                let y0 = self.channel_buf[i0 * ch + c];
                let y1 = self.channel_buf[i1 * ch + c];
                let y2 = self.channel_buf[i2 * ch + c];
                let y3 = self.channel_buf[i3 * ch + c];
                output.push(catmull_rom(y0, y1, y2, y3, t));
            }

            self.frac_pos += step;
        }

        // Descarta frames já consumidos, preservando 1 frame anterior para continuidade cúbica.
        // Em reduções grandes o próximo ponto pode cair em outro pacote.
        // Subtraia somente os frames disponíveis para manter a fase entre blocos.
        let consumed_frames = (self.frac_pos.floor() as usize)
            .saturating_sub(1)
            .min(available_frames);
        if consumed_frames > 0 {
            let drain_samples = consumed_frames * ch;
            self.channel_buf.drain(..drain_samples);
            self.frac_pos -= consumed_frames as f64;
        }
    }
}

fn adapt_channels(input: &[f32], src_ch: usize, dst_ch: usize, out: &mut Vec<f32>) {
    if src_ch == dst_ch {
        out.extend_from_slice(input);
        return;
    }

    let frames = input.len() / src_ch;
    out.reserve(frames * dst_ch);

    for frame in input.chunks_exact(src_ch) {
        match (src_ch, dst_ch) {
            (1, 2) => {
                let s = frame[0];
                out.push(s);
                out.push(s);
            }
            (2, 1) => {
                out.push(0.5 * (frame[0] + frame[1]));
            }
            (n, 1) => {
                let sum: f32 = frame.iter().copied().sum();
                out.push(sum / n as f32);
            }
            (n, 2) if n > 2 => {
                // Downmix simples: canais frontais L/R (+ atenuação de centro quando disponível).
                let center = if n >= 3 { frame[2] * 0.707 } else { 0.0 };
                out.push((frame[0] + center).clamp(-1.0, 1.0));
                out.push((frame[1] + center).clamp(-1.0, 1.0));
            }
            _ => {
                for c in 0..dst_ch {
                    out.push(frame.get(c).copied().unwrap_or(0.0));
                }
            }
        }
    }
}

#[inline]
fn catmull_rom(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    let sample = 0.5
        * ((2.0 * y1)
            + (-y0 + y2) * t
            + (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3) * t2
            + (-y0 + 3.0 * y1 - 3.0 * y2 + y3) * t3);
    sample.clamp(-1.0, 1.0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::f32::consts::PI;

    use super::*;

    #[test]
    fn reducao_em_blocos_curtos_preserva_fase_e_amostras() {
        let input: Vec<f32> = (0..260).map(|i| i as f32 / 260.0).collect();
        let mut expected = Vec::new();
        PcmConverter::new(192_000, 32_000, 2, 2).process(&input, &mut expected);
        assert_eq!(expected.len(), 44);

        for frames in 1..=16 {
            let mut converter = PcmConverter::new(192_000, 32_000, 2, 2);
            let mut actual = Vec::new();
            for chunk in input.chunks(frames * 2) {
                converter.process(chunk, &mut actual);
            }
            assert_eq!(actual, expected, "bloco de {frames} frames");
        }
    }

    #[test]
    fn fast_path_copia_sem_alteracao() {
        let mut conv = PcmConverter::new(48_000, 48_000, 2, 2);
        let input = vec![0.1, -0.2, 0.3, -0.4];
        let mut output = Vec::new();
        conv.process(&input, &mut output);
        assert_eq!(output, input);
    }

    #[test]
    fn converte_mono_para_estereo_e_resample_44100_para_48000() {
        let src_rate = 44_100u32;
        let dst_rate = 48_000u32;
        let mut conv = PcmConverter::new(src_rate, dst_rate, 1, 2);

        // 0.1s de senoide a 440 Hz em mono.
        let src_frames = (src_rate / 10) as usize;
        let input: Vec<f32> = (0..src_frames)
            .map(|i| (2.0 * PI * 440.0 * (i as f32 / src_rate as f32)).sin() * 0.5)
            .collect();

        let mut output = Vec::new();
        for chunk in input.chunks(512) {
            conv.process(chunk, &mut output);
        }

        let out_frames = output.len() / 2;
        let expected_frames = (dst_rate / 10) as usize;
        // Pequena margem para os 3 frames de cauda cúbica.
        assert!((expected_frames - 10..=expected_frames + 10).contains(&out_frames));
        assert!(
            output
                .iter()
                .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
        );
        // Canal L e R devem ser idênticos na conversão mono -> estéreo.
        for pair in output.as_chunks::<2>().0 {
            assert!((pair[0] - pair[1]).abs() < 1e-6);
        }
    }
}
