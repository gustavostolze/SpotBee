use super::*;
use crate::{AudioClient, EqCurve, EqSettings, db::normalize_key};
use rusqlite::{Connection, OptionalExtension, Row, params};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetKey {
    pub id: i64,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EqPreset {
    pub key: PresetKey,
    pub name: String,
    pub curve: EqCurve,
}

#[derive(Default, Debug)]
pub struct PresetPage {
    pub items: Vec<EqPreset>,
    pub invalid: usize,
    pub more: bool,
}

#[derive(Clone, Default, Debug)]
pub struct EqPreference {
    pub settings: EqSettings,
    pub preset: Option<EqPreset>,
    pub detached: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum EqAction {
    Select(PresetKey),
    Enabled(bool),
    Adjust(EqCurve),
    Flat,
}

fn checked_name(name: &str) -> Result<(&str, String)> {
    let trimmed = name.trim();
    let key = normalize_key(trimmed);
    if trimmed.chars().count() > 80
        || name.chars().any(char::is_control)
        || key.is_empty()
        || key == "plano"
    {
        return Err(SpotibeeError::InvalidInput(
            "nome de preset inválido ou reservado".into(),
        ));
    }
    Ok((trimmed, key))
}

// Formato 1: onze decimais independentes de locale, pré-ganho seguido
// pelas bandas em ordem crescente. Nenhum estado específico do driver.
fn encode(curve: EqCurve) -> String {
    std::iter::once(curve.preamp())
        .chain(curve.bands())
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

fn invalid() -> SpotibeeError {
    SpotibeeError::Config("EQ inválido ou de versão incompatível".into())
}

fn decode(format: i64, text: &str) -> Result<EqCurve> {
    if format != 1 {
        return Err(invalid());
    }
    let mut values = text.split_ascii_whitespace();
    let mut read = || {
        values
            .next()
            .ok_or_else(invalid)?
            .parse::<f32>()
            .map_err(|_| invalid())
    };
    let preamp = read()?;
    let mut bands = [0.; 10];
    for v in &mut bands {
        *v = read()?;
    }
    if values.next().is_some() {
        return Err(invalid());
    }
    EqCurve::new(preamp, bands)
}

fn read_preset(row: &Row<'_>) -> Result<EqPreset> {
    let key = PresetKey {
        id: row.get(0)?,
        revision: row.get(1)?,
    };
    let name: String = row.get(2)?;
    if key.id <= 0 || key.revision <= 0 || checked_name(&name)?.1 != row.get::<_, String>(5)? {
        return Err(invalid());
    }
    Ok(EqPreset {
        key,
        name,
        curve: decode(row.get(3)?, &row.get::<_, String>(4)?)?,
    })
}

fn lookup(conn: &Connection, key: PresetKey) -> Result<Option<EqPreset>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id,revision,name,format,curve,name_key FROM eq_presets WHERE id=?1 AND revision=?2",
    )?;
    let mut rows = stmt.query(params![key.id, key.revision])?;
    rows.next()?.map(read_preset).transpose()
}

fn stale() -> SpotibeeError {
    SpotibeeError::InvalidInput("preset removido ou modificado, atualize a lista".into())
}

fn require(conn: &Connection, key: PresetKey) -> Result<EqPreset> {
    lookup(conn, key)?.ok_or_else(stale)
}

pub(super) fn preference(conn: &Connection, client: AudioClient) -> Result<EqPreference> {
    let stored = conn
        .query_row(
            "SELECT format,enabled,preset_id,revision,curve FROM eq_preferences WHERE client=?1",
            [client.key()],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((format, enabled, id, revision, curve)) = stored else {
        return Ok(Default::default());
    };
    if !(0..=1).contains(&enabled) || id.is_some() != revision.is_some() {
        return Err(invalid());
    }
    let settings = EqSettings {
        enabled: enabled == 1,
        curve: decode(format, &curve)?,
    };
    let preset = if let Some((id, revision)) = id.zip(revision) {
        match lookup(conn, PresetKey { id, revision }) {
            Ok(preset) => preset,
            Err(SpotibeeError::Config(_) | SpotibeeError::InvalidInput(_)) => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    Ok(EqPreference {
        settings,
        detached: id.is_some() && preset.is_none(),
        preset,
    })
}

fn store(
    conn: &Connection,
    client: AudioClient,
    settings: EqSettings,
    key: Option<PresetKey>,
) -> Result<()> {
    let rows = conn.execute(
        "INSERT INTO eq_preferences(client,enabled,preset_id,revision,curve) VALUES(?1,?2,?3,?4,?5)
        ON CONFLICT(client) DO UPDATE SET enabled=excluded.enabled,preset_id=excluded.preset_id,
        revision=excluded.revision,curve=excluded.curve WHERE eq_preferences.format=1",
        params![
            client.key(),
            settings.enabled,
            key.map(|k| k.id),
            key.map(|k| k.revision),
            encode(settings.curve)
        ],
    )?;
    if rows != 1 {
        return Err(invalid());
    }
    Ok(())
}

fn insert(conn: &Connection, name: &str, curve: EqCurve) -> Result<EqPreset> {
    let (name, key) = checked_name(name)?;
    let id = conn.execute(
        "INSERT INTO eq_presets(name,name_key,curve) VALUES(?1,?2,?3)
        ON CONFLICT(name_key) DO NOTHING",
        params![name, key, encode(curve)],
    )?;
    if id == 0 {
        return Err(SpotibeeError::InvalidInput("nome de preset em uso".into()));
    }
    Ok(EqPreset {
        key: PresetKey {
            id: conn.last_insert_rowid(),
            revision: 1,
        },
        name: name.into(),
        curve,
    })
}

impl LibraryService {
    pub fn presets(&self, offset: usize) -> Result<PresetPage> {
        let mut stmt=self.db.conn().prepare("SELECT id,revision,name,format,curve,name_key FROM eq_presets ORDER BY name_key LIMIT 101 OFFSET ?1")?;
        let mut rows = stmt.query([offset])?;
        let mut page = PresetPage::default();
        while let Some(row) = rows.next()? {
            if page.items.len() + page.invalid == 100 {
                page.more = true;
                break;
            }
            match read_preset(row) {
                Ok(preset) => page.items.push(preset),
                Err(_) => page.invalid += 1,
            }
        }
        Ok(page)
    }

    pub fn preset(&self, key: PresetKey) -> Result<EqPreset> {
        require(self.db.conn(), key)
    }

    pub fn create_preset(&self, name: &str, curve: EqCurve) -> Result<EqPreset> {
        insert(self.db.conn(), name, curve)
    }

    pub fn duplicate_preset(&self, key: PresetKey, name: &str) -> Result<EqPreset> {
        let tx = self.db.conn().unchecked_transaction()?;
        let copy = insert(&tx, name, require(&tx, key)?.curve)?;
        tx.commit()?;
        Ok(copy)
    }

    pub fn rename_preset(&self, key: PresetKey, name: &str) -> Result<EqPreset> {
        let (name, normalized) = checked_name(name)?;
        let tx = self.db.conn().unchecked_transaction()?;
        let old = require(&tx, key)?;
        tx.execute("UPDATE eq_presets SET name=?1,name_key=?2,revision=revision+1 WHERE id=?3 AND revision=?4",
            params![name,normalized,key.id,key.revision])?;
        tx.execute("UPDATE eq_preferences SET revision=revision+1 WHERE preset_id=?1 AND revision=?2 AND format=1",params![key.id,key.revision])?;
        let new = require(
            &tx,
            PresetKey {
                id: old.key.id,
                revision: key.revision.saturating_add(1),
            },
        )?;
        tx.commit()?;
        Ok(new)
    }

    pub fn delete_preset(&self, key: PresetKey) -> Result<()> {
        let tx = self.db.conn().unchecked_transaction()?;
        require(&tx, key)?;
        tx.execute(
            "DELETE FROM eq_presets WHERE id=?1 AND revision=?2",
            params![key.id, key.revision],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_preset(&self, client: AudioClient, key: PresetKey) -> Result<EqPreset> {
        let tx = self.db.conn().unchecked_transaction()?;
        let settings = preference(&tx, client)?.settings;
        require(&tx, key)?;
        tx.execute(
            "UPDATE eq_presets SET curve=?1,revision=revision+1 WHERE id=?2 AND revision=?3",
            params![encode(settings.curve), key.id, key.revision],
        )?;
        let new = require(
            &tx,
            PresetKey {
                id: key.id,
                revision: key.revision.saturating_add(1),
            },
        )?;
        store(&tx, client, settings, Some(new.key))?;
        tx.commit()?;
        Ok(new)
    }

    pub fn eq_preference(&self, client: AudioClient) -> Result<EqPreference> {
        preference(self.db.conn(), client)
    }

    pub fn configure_eq(&self, client: AudioClient, action: EqAction) -> Result<EqPreference> {
        let tx = self.db.conn().unchecked_transaction()?;
        let (settings, key) = match action {
            EqAction::Flat => (
                EqSettings {
                    enabled: true,
                    ..Default::default()
                },
                None,
            ),
            EqAction::Select(key) => (
                EqSettings {
                    enabled: true,
                    curve: require(&tx, key)?.curve,
                },
                Some(key),
            ),
            EqAction::Adjust(curve) => (
                EqSettings {
                    enabled: true,
                    curve,
                },
                None,
            ),
            EqAction::Enabled(enabled) => {
                let pref = preference(&tx, client)?;
                (
                    EqSettings {
                        enabled,
                        ..pref.settings
                    },
                    pref.preset.map(|p| p.key),
                )
            }
        };
        store(&tx, client, settings, key)?;
        let pref = preference(&tx, client)?;
        tx.commit()?;
        Ok(pref)
    }
}

impl EqPreference {
    pub fn label(&self) -> String {
        if let Some(p) = &self.preset {
            format!("{} · #{} r{}", p.name, p.key.id, p.key.revision)
        } else if self.detached {
            "Personalizado · preset modificado ou removido".into()
        } else if self.settings.curve == EqCurve::default() {
            "Plano".into()
        } else {
            "Personalizado".into()
        }
    }
}
