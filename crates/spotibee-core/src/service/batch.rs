use super::*;
use crate::SpotibeeError;
use rusqlite::{Connection, params};
use std::{collections::BTreeSet, ops::Range};

/// Intervalo da visão ordenada e inversões pontuais. Selecionar tudo custa O(1).
#[derive(Clone, Default, Debug)]
pub struct Selection {
    total: usize,
    range: Range<usize>,
    toggles: BTreeSet<usize>,
}

impl Selection {
    pub fn new(total: usize, range: Range<usize>) -> Self {
        let start = range.start.min(total);
        Self {
            total,
            range: start..range.end.clamp(start, total),
            toggles: Default::default(),
        }
    }

    pub fn contains(&self, i: usize) -> bool {
        self.range.contains(&i) ^ self.toggles.contains(&i)
    }

    pub fn toggle(&mut self, i: usize) {
        if i < self.total && !self.toggles.remove(&i) {
            self.toggles.insert(i);
        }
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn count(&self) -> usize {
        self.range.len() + self.toggles.len() - 2 * self.toggles.range(self.range.clone()).count()
    }

    pub fn first(&self) -> Option<usize> {
        self.toggles
            .range(..self.range.start)
            .next()
            .copied()
            .or_else(|| self.range.clone().find(|i| !self.toggles.contains(i)))
            .or_else(|| self.toggles.range(self.range.end..).next().copied())
    }
}

#[derive(Clone, Debug)]
pub struct Batch {
    pub source: Collection,
    pub query: String,
    pub selection: Selection,
}

#[derive(Debug, Clone)]
pub enum Destination {
    Existing(i64),
    New(String),
}

pub enum BatchAction {
    Append(Destination, Duplicates),
    Favorite,
    Rate(Option<u8>),
    Remove,
}

#[derive(Clone, Copy)]
pub enum Duplicates {
    OnlyNew,
    All,
}

/// A fila em edição já ocupa as posições negativas. Só a projeção nova é filtrada.
pub(crate) fn capture(
    conn: &Connection,
    source: &Collection,
    filter: &str,
    selection: Option<&Selection>,
) -> Result<usize> {
    let n = if *source == Collection::Tracks {
        let (_, _, insert, value) = library_repo::catalog_sql(filter);
        conn.execute(insert, [value])?
    } else {
        browse::capture(conn, source, filter)?
    };
    let Some(s) = selection else { return Ok(n) };
    if n != s.total || s.count() == 0 {
        return Err(SpotibeeError::InvalidInput(
            "A visão mudou ou a seleção está vazia. Selecione novamente.".into(),
        ));
    }
    if s.range == (0..n) && s.toggles.is_empty() {
        return Ok(n);
    }
    conn.execute_batch("CREATE TEMP TABLE flips(pos INTEGER PRIMARY KEY);")?;
    {
        let mut insert = conn.prepare("INSERT INTO flips VALUES(?1)")?;
        for pos in &s.toggles {
            insert.execute([pos])?;
        }
    }
    conn.execute(
        "DELETE FROM active WHERE position>=0 AND
        (position>=?1 AND position<?2)=(position IN (SELECT pos FROM flips))",
        params![s.range.start, s.range.end],
    )?;
    conn.execute_batch("DROP TABLE flips;")?;
    conn.execute(
        "UPDATE active SET position=position+?1 WHERE position>=0",
        [n],
    )?;
    conn.execute("WITH ordered AS MATERIALIZED (
        SELECT position,row_number() OVER(ORDER BY position)-1 AS target FROM active WHERE position>=0)
        UPDATE active SET position=ordered.target FROM ordered WHERE active.position=ordered.position",[])?;
    Ok(s.count())
}

impl LibraryService {
    pub fn apply_batch(&self, batch: &Batch, action: BatchAction) -> Result<usize> {
        let conn = self.db.conn();
        let tx =
            rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch("CREATE TEMP TABLE active(position INTEGER PRIMARY KEY,track_id INTEGER NOT NULL,source_id INTEGER);")?;
        capture(&tx, &batch.source, &batch.query, Some(&batch.selection))?;
        let now = crate::db::unix_timestamp_secs();
        let changed = match action {
            BatchAction::Rate(value)=>{
                validate_rating(value)?;
                tx.execute("UPDATE tracks SET rating=?1,updated_at=?2 WHERE id IN (SELECT track_id FROM active)",params![value,now])?
            }
            BatchAction::Favorite=>tx.execute("INSERT INTO favorites(track_id,added_at)
                SELECT DISTINCT track_id,?1 FROM active WHERE true ON CONFLICT(track_id) DO NOTHING",[now])?,
            BatchAction::Remove=>match batch.source.base(){
                Collection::Playlist(id)=>{
                    let n=tx.execute("DELETE FROM playlist_tracks WHERE playlist_id=?1 AND id IN (SELECT source_id FROM active)",[id])?;
                    tx.execute("UPDATE playlists SET updated_at=?1 WHERE id=?2",params![now,id])?;
                    n
                }
                Collection::Favorites=>tx.execute("DELETE FROM favorites WHERE track_id IN (SELECT track_id FROM active)",[])?,
                _=>return Err(SpotibeeError::InvalidInput("Selecione uma playlist".into())),
            },
            BatchAction::Append(destination,duplicates)=>{
                let id=match destination {
                    Destination::Existing(id)=>id,
                    Destination::New(name)=>library_repo::create_playlist(&tx,&name,None)?,
                };
                let n=tx.execute("WITH chosen AS MATERIALIZED (
                    SELECT track_id,position FROM active WHERE ?2
                    UNION ALL
                    SELECT track_id,min(position) FROM active WHERE NOT ?2 AND track_id NOT IN
                    (SELECT track_id FROM playlist_tracks WHERE playlist_id=?1)
                    GROUP BY track_id)
                    INSERT INTO playlist_tracks(playlist_id,position,track_id,added_at)
                    SELECT ?1,(SELECT coalesce(max(position),-1) FROM playlist_tracks WHERE playlist_id=?1)
                    + row_number() OVER(ORDER BY position),track_id,?3 FROM chosen",params![id,matches!(duplicates,Duplicates::All),now])?;
                if n > 0 {
                    tx.execute("UPDATE playlists SET updated_at=?1 WHERE id=?2",params![now,id])?;
                }
                n
            }
        };
        tx.execute_batch("DROP TABLE temp.active;")?;
        tx.commit()?;
        Ok(changed)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use BatchAction::*;
    use Destination::*;
    use Duplicates::*;

    #[test]
    fn lote_preserva_ocorrencias_e_desfaz_criacao_com_falha() {
        let lib = LibraryService::open_in_memory(Default::default()).unwrap();
        let conn = lib.db.conn();
        conn.execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,1,'a',1,1,'x',1,'C',1,'wav',0,0),(2,1,'b',1,1,'x',1,'B',1,'wav',0,0),(3,1,'c',1,1,'x',1,'A',1,'wav',0,0)").unwrap();
        let origin = lib.create_playlist("Origem", None).unwrap();
        let target = lib.create_playlist("Destino", None).unwrap();
        for id in [2, 1, 2, 3] {
            lib.append_checked(origin, id, true).unwrap();
        }
        lib.append_checked(target, 1, true).unwrap();
        let mut batch = Batch {
            source: Collection::Playlist(origin),
            query: String::new(),
            selection: Selection::new(4, 0..4),
        };
        assert_eq!(
            lib.apply_batch(&batch, Append(Existing(target), OnlyNew))
                .unwrap(),
            2
        );
        assert_eq!(
            lib.apply_batch(&batch, Append(Existing(target), All))
                .unwrap(),
            4
        );
        let ids = lib
            .playlist_occurrences(target, 10, 0)
            .unwrap()
            .into_iter()
            .map(|r| r.item.track.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, [1, 2, 3, 2, 1, 2, 3]);
        assert_eq!(lib.apply_batch(&batch, Favorite).unwrap(), 3);
        assert_eq!(lib.apply_batch(&batch, Rate(Some(0))).unwrap(), 3);
        assert!(lib.apply_batch(&batch, Rate(Some(55))).is_err());
        conn.execute_batch("CREATE TRIGGER falha BEFORE INSERT ON playlist_tracks WHEN new.track_id=1 BEGIN SELECT RAISE(ABORT,'erro'); END;").unwrap();
        assert!(
            lib.apply_batch(&batch, Append(New("Teste".into()), All))
                .is_err()
        );
        assert_eq!(lib.list_playlists().unwrap().len(), 2);
        let old = lib.playlist_occurrences(origin, 10, 0).unwrap();
        batch.selection.toggle(2);
        batch.selection.toggle(3);
        assert_eq!(lib.apply_batch(&batch, Remove).unwrap(), 2);
        assert_eq!(lib.playlist_occurrences(origin, 10, 0).unwrap(), old[2..]);
        assert!(lib.apply_batch(&batch, Remove).is_err());
    }

    #[test]
    fn lote_cem_mil_so_adiciona_novas_uma_vez() {
        let lib = LibraryService::open_in_memory(Default::default()).unwrap();
        lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<100000)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            SELECT i,1,i,1,1,'x',1,printf('%06d',i),1,'wav',1,1 FROM seq").unwrap();
        let id = lib.create_playlist("Grande", None).unwrap();
        let batch = Batch {
            source: Collection::Tracks,
            query: String::new(),
            selection: Selection::new(100000, 0..100000),
        };
        let start = std::time::Instant::now();
        for n in [100000, 0] {
            assert_eq!(
                lib.apply_batch(&batch, Append(Existing(id), OnlyNew))
                    .unwrap(),
                n
            );
        }
        eprintln!("Inclusão e verificação de 100 mil {:?}", start.elapsed());
    }

    #[test]
    fn selecao_total_nao_enumera_faixas() {
        let mut s = Selection::new(100_000, 0..100_000);
        assert!(s.toggles.is_empty());
        s.toggle(0);
        s.toggle(256);
        assert_eq!(s.first(), Some(1));
        assert!(!s.contains(256));
        assert!(s.contains(99_999));
        assert_eq!(s.count(), 99998);
    }
}
