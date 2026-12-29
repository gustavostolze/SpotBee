use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::error::{Result, SpotibeeError};

/// Configuração de diretórios e caminhos locais do Spotibee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    db_path: PathBuf,
    artwork_cache_dir: PathBuf,
}

impl AppConfig {
    /// Resolve os caminhos padrão do sistema operacional (XDG no Linux, AppData no Windows).
    pub fn from_system_dirs() -> Result<Self> {
        let project_dirs = ProjectDirs::from("io", "spotibee", "spotibee").ok_or_else(|| {
            SpotibeeError::Config(
                "não foi possível resolver os diretórios padrão do sistema".to_string(),
            )
        })?;

        let db_path = project_dirs.data_local_dir().join("library.db");
        let artwork_cache_dir = project_dirs.cache_dir().join("artwork");

        Ok(Self {
            db_path,
            artwork_cache_dir,
        })
    }

    /// Cria configuração isolada dentro de um diretório base explícito (útil para CLI `--data-dir` e testes).
    pub fn from_base_dir(base_dir: impl Into<PathBuf>) -> Self {
        let base = base_dir.into();
        Self {
            db_path: base.join("library.db"),
            artwork_cache_dir: base.join("artwork"),
        }
    }

    /// Caminho do arquivo SQLite da biblioteca.
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Diretório de cache de capas deduplicadas por hash BLAKE3.
    pub fn artwork_cache_dir(&self) -> &Path {
        &self.artwork_cache_dir
    }

    /// Garante a criação dos diretórios necessários no sistema de arquivos.
    pub fn ensure_dirs(&self) -> Result<()> {
        if let Some(parent) = self.db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir_all(&self.artwork_cache_dir)?;
        Ok(())
    }
}
