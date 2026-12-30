use std::path::PathBuf;

use thiserror::Error;

/// Tipo de resultado padrão do `spotibee-core`.
pub type Result<T> = std::result::Result<T, SpotibeeError>;

/// Hierarquia tipada de erros do núcleo do Spotibee.
#[derive(Debug, Error)]
pub enum SpotibeeError {
    #[error("erro de I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("erro no banco de dados SQLite: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("falha ao aplicar migração {version}: {reason}")]
    Migration { version: i64, reason: String },

    #[error("falha ao ler metadados de '{path}': {reason}")]
    Metadata { path: PathBuf, reason: String },

    #[error("formato de áudio não suportado: '{0}'")]
    UnsupportedFormat(PathBuf),

    #[error("erro na engine de áudio: {0}")]
    Audio(String),

    #[error("raiz indisponível: {0}")]
    Offline(String),

    #[error("fila ocupada, tente novamente")]
    Busy,

    #[error("recurso não encontrado: {0}")]
    NotFound(String),

    #[error("varredura já em andamento para a raiz {0}")]
    ScanInProgress(i64),

    #[error("entrada inválida: {0}")]
    InvalidInput(String),

    #[error("erro de configuração: {0}")]
    Config(String),

    #[error("erro na fila de reprodução: {0}")]
    Queue(String),
}
