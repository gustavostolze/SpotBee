use super::*;
use crate::SpotibeeError;
use rusqlite::{Connection, params};
use std::sync::{Arc, OnceLock};
use std::{collections::BTreeSet, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewRevision([u8; 16], i64);

#[derive(Debug)]
struct Snapshot {
    source: Collection,
    query: String,
    token: [u8; 16],
    revision: ViewRevision,
}

fn stale() -> SpotibeeError {
    SpotibeeError::InvalidInput(
        "Seleção desatualizada. Nada foi alterado. Selecione novamente.".into(),
    )
}

pub(crate) fn revision(conn: &Connection) -> Result<ViewRevision> {
    Ok(
        conn.query_row("SELECT catalog,revision FROM catalog_revision", [], |r| {
            Ok(ViewRevision(r.get(0)?, r.get(1)?))
        })?,
    )
}

/// Intervalo da visão ordenada e inversões pontuais. Selecionar tudo custa O(1).
#[derive(Clone, Default, Debug)]
pub struct Selection {
    snapshot: Arc<OnceLock<Snapshot>>,
    total: usize,
    range: Range<usize>,
    toggles: BTreeSet<usize>,
}

impl Selection {
    pub fn new(total: usize, range: Range<usize>) -> Self {
        let start = range.start.min(total);
        Self {
            snapshot: Default::default(),
            total,
            range: start..range.end.clamp(start, total),
            toggles: Default::default(),
        }
    }

    /// Reutiliza a mesma ordem capturada para outro intervalo na mesma visão.
    pub fn range(&self, range: Range<usize>) -> Self {
        Self {
            snapshot: self.snapshot.clone(),
            ..Self::new(self.total, range)
        }
    }

    pub fn valid_for(&self, revision: ViewRevision) -> bool {
        self.snapshot.get().is_some_and(|s| s.revision == revision)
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
    let Some(s) = selection else {
        return if *source == Collection::Tracks {
            let (_, _, insert, value) = library_repo::catalog_sql(filter);
            Ok(conn.execute(insert, [value])?)
        } else {
            browse::capture(conn, source, filter)
        };
    };
    let snapshot = s.snapshot.get().ok_or_else(stale)?;
    if let Collection::Playlist(id) = source.base()
        && super::smart::dynamic(conn, *id)?
        && snapshot.revision != revision(conn)?
    {
        return Err(stale());
    }
    if snapshot.source.base() != source.base()
        || snapshot.source.facets() != source.facets()
        || snapshot.query != filter
        || s.count() == 0
    {
        return Err(stale());
    }
    if s.toggles.is_empty() {
        let n = conn.execute(
            "INSERT INTO active(position,track_id,source_id)
             SELECT s.position-?2,s.track_id,s.source_id FROM selection_rows s
             JOIN tracks t ON t.id=s.track_id
             WHERE s.view_id=(SELECT id FROM selection_views WHERE token=?1)
             AND s.position>=?2 AND s.position<?3 ORDER BY s.position",
            params![snapshot.token, s.range.start, s.range.end],
        )?;
        return if n == s.count() { Ok(n) } else { Err(stale()) };
    }
    conn.execute_batch("CREATE TEMP TABLE flips(pos INTEGER PRIMARY KEY);")?;
    {
        let mut insert = conn.prepare("INSERT INTO flips VALUES(?1)")?;
        for pos in &s.toggles {
            insert.execute([pos])?;
        }
    }
    let n = conn.execute(
        "INSERT INTO active(position,track_id,source_id)
         SELECT row_number() OVER(ORDER BY s.position)-1,s.track_id,s.source_id
         FROM selection_rows s JOIN tracks t ON t.id=s.track_id
         WHERE s.view_id=(SELECT id FROM selection_views WHERE token=?1)
         AND (s.position>=?2 AND s.position<?3) != (s.position IN (SELECT pos FROM flips))",
        params![snapshot.token, s.range.start, s.range.end],
    )?;
    conn.execute_batch("DROP TABLE flips;")?;
    if n != s.count() {
        return Err(stale());
    }
    Ok(n)
}

pub(crate) fn freeze(conn: &Connection, batch: &Batch, expected: ViewRevision) -> Result<()> {
    let s = &batch.selection;
    if s.snapshot.get().is_some() {
        return Err(stale());
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if revision(&tx)? != expected {
        return Err(stale());
    }
    tx.execute_batch("CREATE TEMP TABLE active(position INTEGER PRIMARY KEY,track_id INTEGER NOT NULL,source_id INTEGER);")?;
    if capture(&tx, &batch.source, &batch.query, None)? != s.total {
        return Err(stale());
    }
    let token = tx.query_row(
        "INSERT INTO selection_views(token) VALUES(randomblob(16)) RETURNING token",
        [],
        |r| r.get::<_, [u8; 16]>(0),
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO selection_rows SELECT ?1,position,track_id,source_id FROM active",
        [id],
    )?;
    tx.execute("DELETE FROM selection_views WHERE id<=?1-8", [id])?;
    tx.execute_batch("DROP TABLE temp.active;")?;
    tx.commit()?;
    s.snapshot
        .set(Snapshot {
            source: batch.source.clone(),
            query: batch.query.clone(),
            token,
            revision: expected,
        })
        .map_err(|_| stale())
}

impl LibraryService {
    pub fn view_revision(&self) -> Result<ViewRevision> {
        revision(self.db.conn())
    }

    /// Congela a visão usada pela seleção. Clones compartilham a prova.
    pub fn freeze_batch(&self, batch: &Batch, expected: ViewRevision) -> Result<()> {
        freeze(self.db.conn(), batch, expected)
    }

    pub fn first_in_batch(&self, batch: &Batch) -> Result<TrackSummary> {
        let tx = self.db.conn().unchecked_transaction()?;
        tx.execute_batch("CREATE TEMP TABLE active(position INTEGER PRIMARY KEY,track_id INTEGER NOT NULL,source_id INTEGER);")?;
        capture(&tx, &batch.source, &batch.query, Some(&batch.selection))?;
        let id = tx.query_row("SELECT track_id FROM active WHERE position=0", [], |r| {
            r.get(0)
        })?;
        let item = library_repo::get_track_summary(&tx, id)?.ok_or_else(stale)?;
        tx.rollback()?;
        Ok(item)
    }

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
                    super::smart::manual(&tx,*id)?;
                    let n=tx.execute("DELETE FROM playlist_tracks WHERE playlist_id=?1 AND id IN (SELECT source_id FROM active)",[id])?;
                    if n!=batch.selection.count() {return Err(stale());}
                    tx.execute("UPDATE playlists SET updated_at=?1 WHERE id=?2",params![now,id])?;
                    n
                }
                Collection::Favorites=>{
                    let n=tx.execute("DELETE FROM favorites WHERE track_id IN (SELECT track_id FROM active)",[])?;
                    if n!=batch.selection.count(){return Err(stale());}
                    n
                },
                _=>return Err(SpotibeeError::InvalidInput("Selecione uma playlist".into())),
            },
            BatchAction::Append(destination,duplicates)=>{
                let id=match destination {
                    Destination::Existing(id)=>id,
                    Destination::New(name)=>library_repo::create_playlist(&tx,&name,None)?,
                };
                super::smart::manual(&tx,id)?;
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
    fn r03_renomeacao_nao_redireciona_avaliacao() {
        let lib = LibraryService::open_in_memory(Default::default()).unwrap();
        let conn = lib.db.conn();
        conn.execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,1,'a',1,1,'x',1,'A',1,'wav',0,0),(2,1,'b',1,1,'x',1,'B',1,'wav',0,0)").unwrap();
        let batch = Batch {
            source: Collection::Tracks,
            query: String::new(),
            selection: Selection::new(2, 0..1),
        };
        lib.freeze_batch(&batch, lib.view_revision().unwrap())
            .unwrap();
        conn.execute("UPDATE tracks SET title='Z' WHERE id=1", [])
            .unwrap();
        lib.apply_batch(&batch, Rate(Some(90))).unwrap();
        assert_eq!(lib.get_track_detail(2).unwrap().unwrap().rating, None);
        assert_eq!(lib.get_track_detail(1).unwrap().unwrap().rating, Some(90));
    }

    #[test]
    fn outra_conexao_nao_substitui_alvos_e_exclusao_cancela_tudo() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = AppConfig::from_base_dir(temp.path());
        let lib = LibraryService::open(&cfg).unwrap();
        let writer = LibraryService::open(&cfg).unwrap();
        let conn = writer.db.conn();
        conn.execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,1,'a',1,1,'x',1,'A',1,'wav',0,0),(2,1,'b',1,1,'x',1,'B',1,'wav',0,0),(3,1,'c',1,1,'x',1,'C',1,'wav',0,0)").unwrap();
        let mut batch = Batch {
            source: Collection::Tracks,
            query: String::new(),
            selection: Selection::new(3, 0..2),
        };
        assert!(lib.apply_batch(&batch, Favorite).is_err());
        let version = lib.view_revision().unwrap();
        lib.freeze_batch(&batch, version).unwrap();
        conn.execute_batch("DELETE FROM tracks WHERE id=3; UPDATE tracks SET title='Z' WHERE id=1")
            .unwrap();
        assert_eq!(writer.first_in_batch(&batch).unwrap().id, 1);
        batch.query = "B".into();
        assert!(writer.apply_batch(&batch, Favorite).is_err());
        batch.query.clear();
        assert_eq!(lib.apply_batch(&batch, Favorite).unwrap(), 2);
        conn.execute_batch("DELETE FROM tracks WHERE id=2").unwrap();
        assert!(lib.apply_batch(&batch, Rate(Some(60))).is_err());
        assert_eq!(lib.get_track_detail(1).unwrap().unwrap().rating, None);
        batch.selection = Selection::new(1, 0..1);
        assert!(lib.freeze_batch(&batch, version).is_err());
    }

    #[test]
    fn remove_so_a_segunda_duplicata_apos_reordenacao() {
        let lib = LibraryService::open_in_memory(Default::default()).unwrap();
        let conn = lib.db.conn();
        conn.execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,1,'a',1,1,'x',1,'A',1,'wav',0,0)").unwrap();
        let origin = lib.create_playlist("Lista", None).unwrap();
        for _ in 0..3 {
            lib.append_checked(origin, 1, true).unwrap();
        }
        let batch = Batch {
            source: Collection::Playlist(origin),
            query: String::new(),
            selection: Selection::new(3, 1..2),
        };
        lib.freeze_batch(&batch, lib.view_revision().unwrap())
            .unwrap();
        lib.move_playlist_occurrence(origin, 2, 3, true).unwrap();
        assert_eq!(lib.apply_batch(&batch, Remove).unwrap(), 1);
        let ids = lib
            .playlist_occurrences(origin, 10, 0)
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, [1, 3]);
    }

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
        lib.freeze_batch(&batch, lib.view_revision().unwrap())
            .unwrap();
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
        lib.freeze_batch(&batch, lib.view_revision().unwrap())
            .unwrap();
        eprintln!("captura {:?}", start.elapsed());
        for n in [100000, 0] {
            assert_eq!(
                lib.apply_batch(&batch, Append(Existing(id), OnlyNew))
                    .unwrap(),
                n
            );
        }
        eprintln!("Inclusão e verificação de 100 mil {:?}", start.elapsed());
        let mut batch = batch;
        batch.selection.toggle(0);
        batch.selection.toggle(99999);
        lib.db.conn().execute("INSERT INTO tracks(root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,'adicao',1,1,'x',1,'!',1,'wav',0,0)",[]).unwrap();
        assert_eq!(lib.apply_batch(&batch, Favorite).unwrap(), 99998);
        for id in [1, 100000, 100001] {
            assert!(!lib.is_favorite(id).unwrap());
        }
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
