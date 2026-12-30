use super::*;
use crate::GainMode;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioClient {
    Cli,
    Desktop,
}

impl AudioClient {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Desktop => "desktop",
        }
    }
}

pub(super) fn store_gain(conn: &Connection, client: AudioClient, mode: GainMode) -> Result<()> {
    conn.execute(
        "INSERT INTO audio_settings(client,gain_mode) VALUES(?1,?2)
        ON CONFLICT(client) DO UPDATE SET gain_mode=excluded.gain_mode",
        params![client.key(), mode.key()],
    )?;
    Ok(())
}

impl LibraryService {
    pub fn gain_preference(&self, client: AudioClient) -> Result<GainMode> {
        let mode = self
            .db
            .conn()
            .query_row(
                "SELECT gain_mode FROM audio_settings WHERE client=?1",
                [client.key()],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        mode.map_or(Ok(GainMode::Off), |s| s.parse())
    }

    pub fn set_gain_preference(&self, client: AudioClient, mode: GainMode) -> Result<()> {
        store_gain(self.db.conn(), client, mode)
    }
}
