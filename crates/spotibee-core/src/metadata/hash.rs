use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::Result;

const CHUNK_BYTES: usize = 64 * 1024;

/// Calcula hash BLAKE3 parcial de um arquivo (primeiros 64 KiB + últimos 64 KiB + tamanho).
/// Garante leitura O(1) mesmo em arquivos FLAC grandes, ideal para invalidação e detecção de movimentação.
pub fn compute_partial_hash(path: &Path) -> Result<(i64, String)> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();

    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; CHUNK_BYTES];

    let head_read = read_up_to(&mut file, &mut buf)?;
    hasher.update(&buf[..head_read]);

    if len > CHUNK_BYTES as u64 {
        let tail_start = len.saturating_sub(CHUNK_BYTES as u64);
        file.seek(SeekFrom::Start(tail_start))?;
        let tail_read = read_up_to(&mut file, &mut buf)?;
        hasher.update(&buf[..tail_read]);
    }

    hasher.update(&len.to_le_bytes());

    let size_i64 = i64::try_from(len).unwrap_or(i64::MAX);
    Ok((size_i64, hasher.finalize().to_hex().to_string()))
}

/// Calcula hash BLAKE3 completo de um buffer em memória (ex.: deduplicação de capas).
pub fn hash_bytes(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = file.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::io::Write;

    use tempfile::NamedTempFile;

    use super::*;

    #[test]
    fn partial_hash_detecta_alteracoes_no_inicio_e_no_fim() {
        let mut f = NamedTempFile::new().unwrap();
        let data = vec![0xAAu8; 200 * 1024];
        f.write_all(&data).unwrap();
        f.flush().unwrap();

        let (size1, hash1) = compute_partial_hash(f.path()).unwrap();
        assert_eq!(size1, 200 * 1024);

        let mut modified = data;
        modified[200 * 1024 - 1] = 0xBB;
        std::fs::write(f.path(), &modified).unwrap();

        let (size2, hash2) = compute_partial_hash(f.path()).unwrap();
        assert_eq!(size1, size2);
        assert_ne!(hash1, hash2);
    }
}
