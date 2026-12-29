use super::{PlaybackQueue, next_index, previous_index};
use crate::db::{Database, library_repo};
use crate::{Occurrence, RepeatMode, Result, SpotibeeError};
use rusqlite::params;

/// Uma conexão privada do leitor conserva a sequência sem manter uma
/// transação de leitura aberta no catálogo durante a reprodução.
pub(crate) struct ActiveQueue {
    db: Database,
    pub index: usize,
    len: usize,
}

impl ActiveQueue {
    pub fn capture(db: Database, query: &str, index: usize, expected: i64) -> Result<Self> {
        let conn = db.conn();
        conn.execute_batch(
            "PRAGMA temp_store=FILE;
            CREATE TEMP TABLE active (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                position INTEGER UNIQUE NOT NULL,
                track_id INTEGER NOT NULL
            )",
        )?;
        let (_, _, insert, value) = library_repo::catalog_sql(query);
        let len = conn.execute(insert, [value])?;
        let current = Self { db, index, len };
        if index >= len || current.track_id()? != expected {
            return Err(SpotibeeError::Queue(
                "A coleção mudou. Selecione a faixa novamente.".into(),
            ));
        }
        Ok(current)
    }

    fn track_id(&self) -> Result<i64> {
        Ok(self.db.conn().query_row(
            "SELECT track_id FROM active WHERE position=?1",
            [self.index],
            |row| row.get(0),
        )?)
    }

    pub fn page(&self, offset: usize) -> Result<Vec<Occurrence>> {
        let mut stmt=self.db.conn().prepare_cached(
            "SELECT q.track_id, coalesce(t.path,''), coalesce(t.title,'Indisponível'), ar.name, al.title,
                    t.track_number,coalesce(t.disc_number,1),t.year,coalesce(t.duration_ms,0),
                    coalesce(t.codec,''),coalesce(t.is_missing,1),q.id,q.position
             FROM active q LEFT JOIN tracks t ON t.id=q.track_id
             LEFT JOIN artists ar ON ar.id=t.primary_artist_id
             LEFT JOIN albums al ON al.id=t.album_id
             WHERE q.position>=?1 ORDER BY q.position LIMIT ?2")?;
        let rows = stmt.query_map(params![offset, 128], |r| {
            Ok(Occurrence {
                id: r.get(11)?,
                position: r.get(12)?,
                track: library_repo::map_track_summary(r)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn current(&self) -> Result<PlaybackQueue> {
        let id = self.track_id()?;
        let track = library_repo::get_track_summary(self.db.conn(), id)?
            .filter(|t| !t.is_missing)
            .ok_or_else(|| SpotibeeError::NotFound(format!("faixa {id} indisponível")))?;
        Ok(PlaybackQueue::single(track, self.index, self.len))
    }

    pub fn next(&mut self, mode: RepeatMode, manual: bool) -> bool {
        if let Some(index) = next_index(Some(self.index), self.len, mode, manual) {
            self.index = index;
            true
        } else {
            false
        }
    }

    pub fn previous(&mut self, mode: RepeatMode) {
        self.index = previous_index(self.index, self.len, mode);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    fn catalog(count: usize) -> Database {
        let db = Database::open_in_memory().unwrap();
        let conn = db.conn();
        conn.execute(
            "INSERT INTO library_roots(id,path,added_at) VALUES(1,'/music',1)",
            [],
        )
        .unwrap();
        conn.execute("WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<?1)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            SELECT i,1,printf('%d.wav',i),1,1,'x',1,printf('Pista %06d',i),1000,'wav',1,1 FROM seq",[count]).unwrap();
        db
    }

    #[test]
    fn cem_mil_ocorrencias_mantem_ordem_apos_renomear_e_remover() {
        let db = catalog(100_000);
        let start = std::time::Instant::now();
        let mut q = ActiveQueue::capture(db, "", 127, 128).unwrap();
        let prepared = start.elapsed();
        let page = q.page(99_872).unwrap();
        let bytes: i64 =
            q.db.conn()
                .query_row("PRAGMA temp.page_count", [], |r| r.get(0))
                .unwrap();
        let size: i64 =
            q.db.conn()
                .query_row("PRAGMA temp.page_size", [], |r| r.get(0))
                .unwrap();
        eprintln!(
            "preparo {prepared:?}, com página {:?}, {} bytes temporários",
            start.elapsed(),
            bytes * size
        );
        assert_eq!(page.len(), 128);
        assert_eq!(page[127].track.id, 100_000);
        let conn = q.db.conn();
        conn.execute(
            "UPDATE tracks SET path='novo.wav',title='A' WHERE id=129",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM tracks WHERE id=130", []).unwrap();
        assert!(q.next(RepeatMode::Off, true));
        assert_eq!(
            q.current().unwrap().current().unwrap().path.to_str(),
            Some("novo.wav")
        );
        let page = q.page(128).unwrap();
        assert_eq!(page[0].track.id, 129);
        assert!(page[1].track.is_missing);
        assert_eq!(page[2].track.id, 131);
        assert!(q.page(100_000).unwrap().is_empty());
    }

    #[test]
    fn busca_captura_ordem_exibida_e_recusa_ancora_obsoleta() {
        assert!(ActiveQueue::capture(catalog(5), "", 1, 4).is_err());
        let db = catalog(5);
        db.conn()
            .execute(
                "INSERT INTO tracks_fts(rowid,title) SELECT id,title FROM tracks",
                [],
            )
            .unwrap();
        let q = ActiveQueue::capture(db, "pista", 2, 3).unwrap();
        assert_eq!(q.page(0).unwrap()[4].track.id, 5);
    }
}
