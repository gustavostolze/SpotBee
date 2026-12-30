use super::*;
use crate::{GainChoice, GainMode, GainSource, ReplayGain};
use rusqlite::{Connection, Row, types::ValueRef};

/// Um tipo legado incorreto não torna as outras três tags inutilizáveis.
pub(crate) fn fields(row: &Row<'_>, offset: usize) -> rusqlite::Result<ReplayGain> {
    let get = |i: usize| -> rusqlite::Result<Option<f64>> {
        Ok(match row.get_ref(offset + i)? {
            ValueRef::Null => None,
            ValueRef::Integer(n) => Some(n as f64),
            ValueRef::Real(n) => Some(n),
            _ => Some(f64::NAN),
        })
    };
    Ok(ReplayGain {
        track_gain_db: get(0)?,
        album_gain_db: get(1)?,
        track_peak: get(2)?,
        album_peak: get(3)?,
    })
}

pub(crate) fn lookup(conn: &Connection, id: i64, mode: GainMode) -> GainChoice {
    if mode == GainMode::Off {
        return GainChoice::default();
    }
    let result=conn.prepare_cached("SELECT replaygain_track_db,replaygain_album_db,replaygain_track_peak,replaygain_album_peak
        FROM tracks WHERE id=?1 AND is_missing=0").and_then(|mut stmt|stmt.query_row([id],|r|fields(r,0)));
    match result {
        Ok(tags) => tags.choose(mode),
        Err(e) => {
            tracing::debug!(track_id=id,error=%e,"ReplayGain indisponível");
            GainChoice {
                mode,
                source: GainSource::Unavailable,
                ..Default::default()
            }
        }
    }
}

impl LibraryService {
    pub fn replay_gain(&self, track_id: i64, mode: GainMode) -> GainChoice {
        lookup(self.db.conn(), track_id, mode)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn replaygain_cem_mil_por_identidade_e_dados_legados() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        let db = lib.db.conn();
        db.execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at,replaygain_track_db,replaygain_album_db,replaygain_track_peak)
            VALUES(1,1,'A.wav',1,1,'a',1,'Mesmo título',1000,'wav',1,1,-6.42,'quebrado',1.2),
            (2,1,'B.wav',1,1,'b',1,'Mesmo título',1000,'wav',1,1,1.25,0,0);
            WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<100000)
            INSERT INTO playback_queue SELECT i-1,1+i%2,0 FROM seq;").unwrap();
        let first = lib.replay_gain(1, GainMode::Album);
        assert_eq!(first.source, GainSource::Track);
        assert_eq!(first.requested_db, Some(-6.42));
        assert!(first.invalid);
        let second = lib.replay_gain(2, GainMode::Album);
        assert_eq!(second.requested_db, Some(0.));
        assert_eq!(second.peak, None);
        assert_eq!(second.source, GainSource::Album);
        assert_eq!(
            lib.get_track_detail(1)
                .unwrap()
                .unwrap()
                .replay_gain
                .album_gain_db,
            None
        );
        let start = std::time::Instant::now();
        for i in 0..10000 {
            assert_eq!(
                lib.replay_gain(i % 2 + 1, GainMode::Album),
                if i % 2 == 0 { first } else { second }
            );
        }
        eprintln!("elapsed 10 mil consultas {:?}", start.elapsed());
        let empty = Connection::open_in_memory().unwrap();
        assert_eq!(lookup(&empty, 1, GainMode::Off), GainChoice::default());
        assert_eq!(
            lookup(&empty, 1, GainMode::Album).source,
            GainSource::Unavailable
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod preferences_tests {
    use super::*;
    use crate::AudioClient::{Cli, Desktop};

    #[test]
    fn preferencias_de_ganho_sao_independentes_e_atomicas() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        for client in [Cli, Desktop] {
            assert_eq!(lib.gain_preference(client).unwrap(), GainMode::Off)
        }
        lib.set_gain_preference(Desktop, GainMode::Album).unwrap();
        lib.set_gain_preference(Cli, GainMode::Track).unwrap();
        assert_eq!(lib.gain_preference(Desktop).unwrap(), GainMode::Album);
        assert_eq!(lib.gain_preference(Cli).unwrap(), GainMode::Track);
        lib.db.conn().execute_batch("UPDATE audio_settings SET gain_mode='quebrado' WHERE client='cli';
            CREATE TRIGGER falha BEFORE UPDATE ON audio_settings BEGIN SELECT raise(ABORT,'falha'); END;").unwrap();
        assert!(lib.gain_preference(Cli).is_err());
        assert!(lib.set_gain_preference(Desktop, GainMode::Off).is_err());
        assert_eq!(lib.gain_preference(Desktop).unwrap(), GainMode::Album);
        assert!("inexistente".parse::<GainMode>().is_err());
    }
}
