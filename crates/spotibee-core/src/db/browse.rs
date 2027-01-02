use super::library_repo::{library_columns, map_library_track};
use crate::{Collection, Directory, Entry, LibraryTrack, Result, SortKey, TrackOrder};
use rusqlite::{Connection, OptionalExtension, params};

pub(crate) fn directory(
    conn: &Connection,
    kind: &Directory,
    filter: &str,
    limit: usize,
    offset: usize,
) -> Result<(usize, Vec<Entry>)> {
    if let Directory::Folders(root, path) = kind {
        let mut stmt=conn.prepare_cached("WITH paths AS (
            SELECT substr(replace(path,char(92),'/'),length(?2)+1) AS rest
            FROM tracks WHERE root_id=?1 AND is_missing=0 AND instr(replace(path,char(92),'/'),?2)=1
        ), children AS (SELECT substr(rest,1,instr(rest,'/')-1) AS child FROM paths WHERE instr(rest,'/')>0)
        SELECT child,count(*),count(*) OVER() FROM children WHERE (?3='' OR matches_filter(?3,child))
        GROUP BY child ORDER BY child COLLATE NOCASE,child LIMIT ?4 OFFSET ?5")?;
        let mut count = 0;
        let entries = stmt
            .query_map(params![root, path, filter, limit, offset], |r| {
                count = r.get(2)?;
                Ok(Entry {
                    id: *root,
                    name: r.get(0)?,
                    description: format!("{} faixa(s)", r.get::<_, usize>(1)?),
                    cover: None,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        if count == 0 && (offset > 0 || limit == 0) {
            count = stmt
                .query_row(params![root, path, filter, 1, 0], |r| r.get(2))
                .optional()?
                .unwrap_or(0);
        }
        return Ok((count, entries));
    }
    let (sql, id) = match kind {
        Directory::RecentPlaylists => ("SELECT p.id,p.name,CASE WHEN p.is_smart<>0 OR p.smart_query IS NOT NULL THEN 'Playlist inteligente' ELSE printf('%d faixa(s)',count(pt.id)) END,coalesce(custom.cache_path,max(aw.cache_path)),count(*) OVER()
            FROM playlists p LEFT JOIN playlist_tracks pt ON pt.playlist_id=p.id LEFT JOIN tracks t ON t.id=pt.track_id
            LEFT JOIN artwork custom ON custom.id=p.artwork_id LEFT JOIN albums al ON al.id=t.album_id
            LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE ?1=0 AND (?2='' OR matches_filter(?2,p.name)) GROUP BY p.id ORDER BY p.updated_at DESC,p.id DESC LIMIT ?3 OFFSET ?4",0),
        Directory::RecentAlbums => ("SELECT al.id,al.title,coalesce(ar.name,'Sem artista'),max(aw.cache_path),count(*) OVER()
            FROM albums al JOIN tracks t ON t.album_id=al.id AND t.is_missing=0
            LEFT JOIN artists ar ON ar.id=al.album_artist_id
            LEFT JOIN artwork aw ON aw.id=coalesce(al.artwork_id,t.artwork_id)
            WHERE ?1=0 AND (?2='' OR matches_filter(?2,al.title)) GROUP BY al.id ORDER BY max(t.added_at) DESC,al.id DESC LIMIT ?3 OFFSET ?4",0),
        Directory::TopArtists => ("SELECT ar.id,ar.name,printf('%d reproduções',sum(t.play_count)),max(aw.cache_path),count(*) OVER()
            FROM artists ar JOIN tracks t ON t.primary_artist_id=ar.id AND t.is_missing=0 AND t.play_count>0
            LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE ?1=0 AND (?2='' OR matches_filter(?2,ar.name)) GROUP BY ar.id ORDER BY sum(t.play_count) DESC,ar.id LIMIT ?3 OFFSET ?4",0),
        Directory::Playlists => ("SELECT p.id,p.name,CASE WHEN p.is_smart<>0 OR p.smart_query IS NOT NULL THEN 'Playlist inteligente' ELSE printf('%d faixa(s)',count(pt.id)) END,NULL,count(*) OVER() FROM playlists p LEFT JOIN playlist_tracks pt ON pt.playlist_id=p.id WHERE ?1=0 AND (?2='' OR matches_filter(?2,p.name)) GROUP BY p.id ORDER BY p.name COLLATE NOCASE,p.id LIMIT ?3 OFFSET ?4",0),
        Directory::Folders(..) | Directory::Roots => ("SELECT id,replace(path,char(92),'/'),'Pasta indexada',NULL,count(*) OVER()
            FROM library_roots WHERE ?1=0 AND (?2='' OR matches_filter(?2,path)) ORDER BY path LIMIT ?3 OFFSET ?4",0),
        Directory::Albums => ("SELECT al.id,al.title,coalesce(ar.name,'Sem artista') || ' · ' || count(*) || ' faixa(s)',
            max(aw.cache_path),count(*) OVER()
            FROM albums al JOIN tracks t ON t.album_id=al.id AND t.is_missing=0
            LEFT JOIN artists ar ON ar.id=al.album_artist_id
            LEFT JOIN artwork aw ON aw.id=coalesce(al.artwork_id,t.artwork_id)
            WHERE ?1=0 AND (?2='' OR matches_filter(?2,al.title))
            GROUP BY al.id ORDER BY al.title COLLATE NOCASE,al.id LIMIT ?3 OFFSET ?4",0),
        Directory::Artists => ("WITH credits AS (
            SELECT primary_artist_id AS artist,id AS track,artwork_id AS art FROM tracks WHERE is_missing=0
            UNION SELECT ta.artist_id,t.id,t.artwork_id FROM track_artists ta JOIN tracks t ON t.id=ta.track_id WHERE t.is_missing=0
            UNION SELECT a.album_artist_id,t.id,t.artwork_id FROM albums a JOIN tracks t ON t.album_id=a.id WHERE t.is_missing=0)
            SELECT ar.id,ar.name,printf('%d faixa(s)',count(*)),max(aw.cache_path),count(*) OVER()
            FROM artists ar JOIN credits c ON c.artist=ar.id LEFT JOIN artwork aw ON aw.id=c.art
            WHERE ?1=0 AND (?2='' OR matches_filter(?2,ar.name))
            GROUP BY ar.id ORDER BY ar.name COLLATE NOCASE,ar.id LIMIT ?3 OFFSET ?4",0),
        Directory::Discography(id) => ("SELECT al.id,al.title,
            CASE WHEN al.album_artist_id=?1 THEN 'Discografia' ELSE 'Participação' END || ' · ' || coalesce(ar.name,'Sem artista'),
            max(aw.cache_path),count(*) OVER()
            FROM albums al JOIN tracks t ON t.album_id=al.id AND t.is_missing=0
            LEFT JOIN artists ar ON ar.id=al.album_artist_id
            LEFT JOIN artwork aw ON aw.id=coalesce(al.artwork_id,t.artwork_id)
            WHERE (al.album_artist_id=?1 OR t.primary_artist_id=?1 OR EXISTS(
                SELECT 1 FROM track_artists ta WHERE ta.track_id=t.id AND ta.artist_id=?1))
            AND (?2='' OR matches_filter(?2,al.title))
            GROUP BY al.id ORDER BY al.year DESC,al.title COLLATE NOCASE,al.id LIMIT ?3 OFFSET ?4",*id),
    };
    let mut count = 0;
    let mut stmt = conn.prepare_cached(sql)?;
    let entries = stmt
        .query_map(params![id, filter, limit, offset], |r| {
            count = r.get(4)?;
            Ok(Entry {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                cover: r.get::<_, Option<String>>(3)?.map(Into::into),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    if count == 0 && (offset > 0 || limit == 0) {
        count = stmt
            .query_row(params![id, filter, 1, 0], |r| r.get(4))
            .optional()?
            .unwrap_or(0);
    }
    Ok((count, entries))
}

// Um conjunto por dimensão. Os vetores são parâmetros, inclusive nomes com aspas.
// A consulta da regra inteligente já foi limitada ao formar smart_result.
macro_rules! predicate {
    () => {
        " AND (?5 IS NULL OR t.id IN (
            SELECT tg.track_id FROM track_genres tg JOIN genres g ON g.id=tg.genre_id
            WHERE g.name IN (SELECT value FROM json_each(?5))))
          AND (?6 IS NULL OR t.codec COLLATE NOCASE IN (SELECT value FROM json_each(?6)))
          AND (?7 IS NULL OR t.year>=?7) AND (?8 IS NULL OR t.year<=?8)
          AND (?9 IS NULL OR CASE WHEN ?9=-1 THEN t.rating IS NULL
                WHEN ?10 THEN t.rating>=?9 ELSE t.rating=?9 END)
          AND (NOT ?11 OR t.id IN (SELECT track_id FROM favorites))"
    };
}

struct Bindings {
    genres: Option<String>,
    formats: Option<String>,
    from: Option<i32>,
    to: Option<i32>,
    rating: Option<i32>,
    minimum: bool,
    favorites: bool,
}

impl Bindings {
    fn new(facets: Option<&crate::Facets>) -> Result<Self> {
        use crate::RatingFilter::*;
        let empty = crate::Facets::default();
        let f = facets.unwrap_or(&empty);
        let encode = |values: &[String]| {
            (!values.is_empty())
                .then(|| serde_json::to_string(values))
                .transpose()
                .map_err(|err| crate::SpotibeeError::InvalidInput(err.to_string()))
        };
        if matches!((f.from_year,f.to_year),(Some(a),Some(b)) if a>b) {
            return Err(crate::SpotibeeError::InvalidInput(
                "Intervalo de anos invertido".into(),
            ));
        }
        let rating = match f.rating {
            Any => None,
            Unrated => Some(-1),
            Exact(value) | AtLeast(value) => {
                crate::service::validate_rating(Some(value))?;
                Some(i32::from(value))
            }
        };
        Ok(Self {
            genres: encode(&f.genres)?,
            formats: encode(&f.formats)?,
            from: f.from_year,
            to: f.to_year,
            rating,
            minimum: matches!(f.rating, AtLeast(_)),
            favorites: f.favorites,
        })
    }
}

macro_rules! arguments {
    ($id:expr,$filter:expr,$path:expr,$recursive:expr,$b:ident $(,$extra:expr)*) => {
        params![$id,$filter,$path,$recursive,$b.genres,$b.formats,$b.from,$b.to,$b.rating,$b.minimum,$b.favorites $(,$extra)*]
    };
}

// A lista e a captura da fila compartilham os mesmos predicados e desempates.
macro_rules! statements {
    ($from:literal, $order:expr, $id:expr, $occurrence:literal, $date:literal) => {
        (
            concat!(
                "WITH matches AS MATERIALIZED (SELECT t.id AS track_id,", $occurrence, " AS occurrence,",
                $date, " AS display_date,row_number() OVER(ORDER BY ",$order,") AS pos ",$from,predicate!(),"),
                 page AS (SELECT * FROM matches WHERE pos>?13 ORDER BY pos LIMIT ?12)
                 SELECT ",library_columns!(),", totals.n, page.occurrence,
                 strftime('%d/%m/%Y %H:%M',page.display_date,'unixepoch','localtime')
                 FROM (SELECT count(*) AS n FROM matches) totals LEFT JOIN page ON true
                 LEFT JOIN tracks t ON t.id=page.track_id LEFT JOIN artists ar ON ar.id=t.primary_artist_id
                 LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
                 ORDER BY page.pos"
            ),
            concat!(
                "INSERT INTO active(position,track_id,source_id) SELECT row_number() OVER(ORDER BY ",
                $order, ")-1,t.id,", $occurrence, " ", $from, predicate!()
            ),
            $id,
        )
    };
}

// Só literais entram no SQL. A direção não inverte o desempate por ID.
macro_rules! collection_sql {
    ($order:expr,$from:literal,$default:literal,$id:expr) => {
        collection_sql!(
            $order,
            $from,
            $default,
            $id,
            "NULL",
            "NULL",
            "t.id",
            "t.added_at"
        )
    };
    ($order:expr,$from:literal,$default:literal,$id:expr,$occ:literal,$date:literal,$tie:literal,$added:literal) => {{
        macro_rules! select {
            ($key:expr) => {
                statements!($from, concat!($key, ",", $tie), $id, $occ, $date)
            };
        }
        macro_rules! direction {
            ($key:literal,$desc:expr) => {
                if $desc {
                    select!(concat!($key, " DESC NULLS LAST"))
                } else {
                    select!(concat!($key, " ASC NULLS LAST"))
                }
            };
        }
        match $order {
            Some(TrackOrder { key, descending }) => match key {
                SortKey::Title => direction!("t.title COLLATE NOCASE", descending),
                SortKey::Artist => direction!("ar.name COLLATE NOCASE", descending),
                SortKey::Album => direction!("al.title COLLATE NOCASE", descending),
                SortKey::Duration => direction!("t.duration_ms", descending),
                SortKey::Rating => direction!("t.rating", descending),
                SortKey::Year => direction!("t.year", descending),
                SortKey::Plays => direction!("t.play_count", descending),
                SortKey::LastPlayed => direction!("t.last_played_at", descending),
                SortKey::Disc if descending => {
                    select!("t.disc_number DESC,t.track_number DESC NULLS LAST")
                }
                SortKey::Disc => select!("t.disc_number,t.track_number NULLS LAST"),
                SortKey::Added => direction!($added, descending),
                SortKey::Relevance => select!($default),
            },
            None => select!($default),
        }
    }};
}

fn sql(source: &Collection, fts: bool) -> (&'static str, &'static str, i64) {
    let order = source.order();
    match source.base() {
        Collection::Ordered(inner, _) | Collection::Filtered(inner,_) => sql(inner,fts),
        Collection::Playlist(id)=>collection_sql!(order,
            "FROM playlist_tracks pt JOIN tracks t ON t.id=pt.track_id LEFT JOIN artists ar ON ar.id=t.primary_artist_id
            LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE pt.playlist_id=?1 AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))",
            "pt.position",*id,"pt.id","pt.added_at","pt.id","pt.added_at"),
        Collection::Favorites=>collection_sql!(order,
            "FROM favorites f JOIN tracks t ON t.id=f.track_id LEFT JOIN artists ar ON ar.id=t.primary_artist_id
            LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE ?1=0 AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))",
            "f.added_at DESC",0,"NULL","f.added_at","t.id","f.added_at"),
        Collection::Folder(id,_,_) => collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
             LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
             WHERE t.is_missing=0 AND t.root_id=?1 AND instr(replace(t.path,char(92),'/'),?3)=1
             AND (?4 OR instr(substr(replace(t.path,char(92),'/'),length(?3)+1),'/')=0)
             AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))","t.title COLLATE NOCASE",*id),
        Collection::Album(id) => collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
             LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
             WHERE t.is_missing=0 AND t.album_id=?1 AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))",
            "t.disc_number,t.track_number IS NULL,t.track_number,t.title COLLATE NOCASE",*id),
        Collection::RecentlyPlayed => collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
            LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE t.is_missing=0 AND ?1=0 AND t.last_played_at IS NOT NULL AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))","t.last_played_at DESC",0),
        Collection::TopTracks => collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
            LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE t.is_missing=0 AND ?1=0 AND t.play_count>0 AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))","t.play_count DESC",0),
        Collection::Rated => collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
            LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE t.is_missing=0 AND ?1=0 AND t.rating IS NOT NULL AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))","t.rating DESC",0),
        Collection::LocalTracks=>collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
             LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
             WHERE t.is_missing=0 AND ?1=0 AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))",
            "t.title COLLATE NOCASE",0),
        Collection::Tracks if fts => {
            macro_rules! ranked {
                ($rank:literal) => {
                    collection_sql!(order,
                        "FROM tracks_fts f JOIN tracks t ON t.id=f.rowid LEFT JOIN artists ar ON ar.id=t.primary_artist_id
                         LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
                         WHERE ?1=0 AND tracks_fts MATCH ?2 AND t.is_missing=0",
                        $rank,0)
                };
            }
            if order == Some(TrackOrder {key:SortKey::Relevance,descending:true}) {
                ranked!("f.rank DESC,t.title COLLATE NOCASE")
            } else {
                ranked!("f.rank,t.title COLLATE NOCASE")
            }
        }
        Collection::Tracks => collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
             LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
             WHERE t.is_missing=0 AND ?1=0 AND (?2='' OR instr(t.title,?2)>0 OR instr(ar.name,?2)>0
                OR instr(al.title,?2)>0 OR instr(t.path,?2)>0)",
            "t.title COLLATE NOCASE",0),
        Collection::Artist(id) => collection_sql!(order,
            "FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
             LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
             WHERE t.is_missing=0 AND (t.primary_artist_id=?1 OR al.album_artist_id=?1 OR
                EXISTS(SELECT 1 FROM track_artists ta WHERE ta.track_id=t.id AND ta.artist_id=?1))
             AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))",
            "t.title COLLATE NOCASE",*id),
    }
}

fn search<'a>(source: &Collection, filter: &'a str) -> (bool, std::borrow::Cow<'a, str>) {
    if source.base() == &Collection::Tracks {
        let fts = super::library_repo::build_fts_query(filter);
        if !fts.is_empty() {
            return (true, fts.into());
        }
        return (false, filter.trim().into());
    }
    (false, filter.into())
}

pub(crate) fn page(
    conn: &Connection,
    source: &Collection,
    filter: &str,
    limit: usize,
    offset: usize,
) -> Result<(usize, Vec<LibraryTrack>)> {
    // A Home obtém somente os resumos visíveis. Contar no índice evita
    // materializar todos os metadados na janela do SQLite antes do LIMIT.
    if filter.is_empty() {
        macro_rules! highlights {
            ($predicate:literal,$key:literal) => {{
                let total=conn.query_row(concat!("SELECT count(*) FROM tracks t WHERE t.is_missing=0 AND ",$predicate),[],|r|r.get(0))?;
                let mut stmt=conn.prepare_cached(concat!(
                    "SELECT ", library_columns!(), "
                    FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
                    LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
                    WHERE t.is_missing=0 AND ",$predicate," ORDER BY ",$key," DESC,t.id LIMIT ?1 OFFSET ?2"))?;
                let rows=stmt.query_map(params![limit,offset],map_library_track)?.collect::<rusqlite::Result<_>>()?;
                return Ok((total,rows));
            }};
        }
        match source {
            Collection::RecentlyPlayed => {
                highlights!("t.last_played_at IS NOT NULL", "t.last_played_at")
            }
            Collection::Rated => highlights!("t.rating IS NOT NULL", "t.rating"),
            Collection::TopTracks => highlights!("t.play_count>0", "t.play_count"),
            _ => {}
        }
    }
    let (fts, filter) = search(source, filter);
    let (select, _, id) = sql(source, fts);
    let (prefix, recursive) = match source.base() {
        Collection::Folder(_, path, recursive) => (path.as_str(), *recursive),
        _ => ("", false),
    };
    let b = Bindings::new(source.facets())?;
    read_page(
        conn,
        select,
        arguments!(id, filter, prefix, recursive, b, limit, offset),
    )
}

pub(crate) fn smart_sql(order: Option<TrackOrder>) -> (&'static str, &'static str, i64) {
    collection_sql!(order,
        "FROM smart_result sr JOIN tracks t ON t.id=sr.track_id LEFT JOIN artists ar ON ar.id=t.primary_artist_id
         LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
         WHERE ?1=0 AND (?2='' OR matches_filter(?2,t.title,ar.name,al.title))",
        "sr.position",0)
}

pub(crate) fn smart_page(
    conn: &Connection,
    total: usize,
    facets: Option<&crate::Facets>,
    filter: &str,
    order: Option<TrackOrder>,
    limit: usize,
    offset: usize,
) -> Result<(usize, Vec<LibraryTrack>)> {
    if facets.is_none() && filter.is_empty() && order.is_none() {
        let mut stmt=conn.prepare_cached(concat!("SELECT ",library_columns!(),"
            FROM smart_result sr JOIN tracks t ON t.id=sr.track_id LEFT JOIN artists ar ON ar.id=t.primary_artist_id
            LEFT JOIN albums al ON al.id=t.album_id LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
            WHERE sr.position>?1 ORDER BY sr.position LIMIT ?2"))?;
        let rows = stmt
            .query_map(params![offset, limit], map_library_track)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok((total, rows));
    }
    let b = Bindings::new(facets)?;
    read_page(
        conn,
        smart_sql(order).0,
        arguments!(0, filter, "", false, b, limit, offset),
    )
}

fn read_page(
    conn: &Connection,
    select: &str,
    args: impl rusqlite::Params,
) -> Result<(usize, Vec<LibraryTrack>)> {
    let mut stmt = conn.prepare_cached(select)?;
    let mut count = 0;
    let mut cursor = stmt.query(args)?;
    let mut rows = Vec::new();
    while let Some(r) = cursor.next()? {
        count = r.get(20)?;
        if r.get_ref(0)?.data_type() == rusqlite::types::Type::Null {
            break;
        }
        let mut item = map_library_track(r)?;
        item.occurrence_id = r.get(21)?;
        item.added_local = r.get(22)?;
        rows.push(item);
    }
    Ok((count, rows))
}

pub(crate) fn capture(conn: &Connection, source: &Collection, filter: &str) -> Result<usize> {
    let (fts, filter) = search(source, filter);
    let b = Bindings::new(source.facets())?;
    if let Collection::Playlist(id) = source.base()
        && crate::service::smart::dynamic(conn, *id)?
    {
        crate::service::smart::prepare(conn, *id)?;
        return Ok(conn.execute(
            smart_sql(source.order()).1,
            arguments!(0, filter, "", false, b),
        )?);
    }
    let (_, insert, id) = sql(source, fts);
    if let Collection::Folder(_, path, recursive) = source.base() {
        return Ok(conn.execute(insert, arguments!(id, filter, path, recursive, b))?);
    }
    Ok(conn.execute(insert, arguments!(id, filter, "", false, b))?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::db::Database;

    fn sample() -> Database {
        let db = Database::open_in_memory().unwrap();
        db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
          INSERT INTO artists(id,name,normalized_name) VALUES(1,'Sol','sol'),(2,'Lua','lua');
          INSERT INTO albums(id,title,normalized_key,album_artist_id) VALUES(1,'Céu','a',1),(2,'Céu','b',2);
          INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,album_id,primary_artist_id,duration_ms,codec,added_at,updated_at)
          VALUES(1,1,'a',1,1,'x',1,'Um',1,1,5,'wav',0,0),(2,1,'b',1,1,'y',1,'Dois',2,2,5,'wav',0,0);
          INSERT INTO track_artists VALUES(2,1,'featuring',0),(2,1,'composer',1);").unwrap();
        db
    }

    #[test]
    fn facetas_preservam_ocorrencias_contagem_e_captura() {
        let db = sample();
        let conn = db.conn();
        conn.execute_batch(
            "UPDATE tracks SET rating=90,year=2024 WHERE id=1;
            INSERT INTO favorites VALUES(1,0);
            INSERT INTO genres VALUES(1,'Rock d''água','rock');
            INSERT INTO track_genres VALUES(1,1,0);
            INSERT INTO playlists(id,name,created_at,updated_at) VALUES(1,'ABA',0,0);
            INSERT INTO playlist_tracks VALUES(1,1,0,1,0),(2,1,1,2,0),(3,1,2,1,0);
            CREATE TEMP TABLE active(position INTEGER PRIMARY KEY,track_id,source_id);",
        )
        .unwrap();
        let source = Collection::Playlist(1).filtered(crate::Facets {
            genres: vec!["Rock d'água".into(), "Metal".into()],
            formats: vec!["WAV".into(), "flac".into()],
            from_year: Some(2024),
            to_year: Some(2024),
            rating: crate::RatingFilter::AtLeast(80),
            favorites: true,
        });
        let (count, rows) = page(conn, &source, "", 1, 1).unwrap();
        assert_eq!(count, 2);
        assert_eq!(rows[0].occurrence_id, Some(3));
        assert_eq!(capture(conn, &source, "").unwrap(), 2);
        assert_eq!(
            conn.query_row("SELECT source_id FROM active WHERE position=1", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            3
        );
    }

    #[test]
    fn r08_busca_portugues_e_literais_no_escopo_da_playlist() {
        let db = sample();
        let conn = db.conn();
        conn.execute_batch(
            "UPDATE tracks SET title='Água d''ouro %_' WHERE id=1;
            INSERT INTO playlists(id,name,created_at,updated_at) VALUES(1,'Verão',1,1);
            INSERT INTO playlist_tracks VALUES(1,1,0,1,1),(2,1,1,1,1);
            INSERT INTO tracks_fts(rowid,title) SELECT id,title FROM tracks;",
        )
        .unwrap();
        let source = Collection::Playlist(1);
        for query in [
            "Água",
            "água",
            "agua",
            "a\u{301}gua",
            "d'ouro",
            "%",
            "_",
            "Sol",
            "ceu",
            "sol agua",
        ] {
            let (n, rows) = page(conn, &source, query, 10, 0).unwrap();
            assert_eq!(n, 2, "{query}");
            assert_eq!(rows[0].track.title, "Água d'ouro %_");
            assert_ne!(rows[0].occurrence_id, rows[1].occurrence_id);
        }
        conn.execute_batch("CREATE TEMP TABLE active(position INTEGER PRIMARY KEY,track_id INTEGER,source_id INTEGER)").unwrap();
        assert_eq!(capture(conn, &source, "sol agua").unwrap(), 2);
        let (_, matching) = page(conn, &source, "sol agua", 2, 0).unwrap();
        for (pos, row) in matching.iter().enumerate() {
            let captured: i64 = conn
                .query_row(
                    "SELECT source_id FROM active WHERE position=?1",
                    [pos],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(Some(captured), row.occurrence_id);
        }
        assert_eq!(
            page(conn, &Collection::LocalTracks, "sol ceu", 2, 0)
                .unwrap()
                .0,
            1
        );
        assert_eq!(page(conn, &source, "Lua", 1, 0).unwrap().0, 0);
        assert_eq!(
            directory(conn, &Directory::Playlists, "VERAO", 0, 0)
                .unwrap()
                .0,
            1
        );
        for term in ["Água", "água", "agua"] {
            assert_eq!(
                super::super::library_repo::count_tracks(conn, term).unwrap(),
                1
            );
        }
    }

    #[test]
    fn r09_paginas_vazias_preservam_contagem() {
        let db = sample();
        let conn = db.conn();
        conn.execute_batch(
            "INSERT INTO playlists(id,name,created_at,updated_at) VALUES(1,'Uma',1,1);
            INSERT INTO playlist_tracks VALUES(1,1,0,1,1);",
        )
        .unwrap();
        for (limit, offset) in [(1, 1), (0, 0), (0, 9)] {
            let (total, rows) = page(conn, &Collection::Playlist(1), "", limit, offset).unwrap();
            assert_eq!((total, rows.len()), (1, 0));
            assert_eq!(
                directory(conn, &Directory::Playlists, "", limit, offset)
                    .unwrap()
                    .0,
                1
            );
        }
        conn.execute("DELETE FROM playlist_tracks", []).unwrap();
        assert_eq!(page(conn, &Collection::Playlist(1), "", 1, 1).unwrap().0, 0);
    }

    #[test]
    fn filtro_profundo_em_playlist() {
        let db = sample();
        let conn = db.conn();
        let size = if cfg!(debug_assertions) { 1000 } else { 100000 };
        conn.execute("WITH RECURSIVE n(i) AS (VALUES(3) UNION ALL SELECT i+1 FROM n WHERE i<?1)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            SELECT i,1,i,1,1,'x',1,'Faixa',5000,'wav',0,0 FROM n",[size]).unwrap();
        conn.execute_batch(
            "INSERT INTO playlists(id,name,created_at,updated_at) VALUES(1,'Grande',1,1);
            INSERT INTO playlist_tracks SELECT id,1,id,id,1 FROM tracks",
        )
        .unwrap();
        let source = Collection::Playlist(1);
        for offset in [0, size - 130] {
            let start = std::time::Instant::now();
            let (count, rows) = page(conn, &source, "faixa", 128, offset).unwrap();
            eprintln!("página {offset} {:?}", start.elapsed());
            assert_eq!((count, rows.len()), (size - 2, 128));
        }
    }

    #[test]
    fn pastas_usam_indice_sem_confundir_raizes_ou_prefixos() {
        let db = sample();
        let conn = db.conn();
        conn.execute_batch(
            "INSERT INTO library_roots VALUES(2,'/m2',0,NULL);
            UPDATE tracks SET path='/m/a%/x' WHERE id=1;
            UPDATE tracks SET path='/m/a%/sub/y' WHERE id=2;",
        )
        .unwrap();
        assert_eq!(directory(conn, &Directory::Roots, "", 1, 0).unwrap().0, 2);
        assert_eq!(
            directory(conn, &Directory::Folders(1, "/m/a%/".into()), "", 10, 0)
                .unwrap()
                .1[0]
                .name,
            "sub"
        );
        for (id, recursive, expected) in [(1, true, 2), (1, false, 1), (2, true, 0)] {
            let source = Collection::Folder(id, "/m/a%/".into(), recursive);
            assert_eq!(page(conn, &source, "", 10, 0).unwrap().0, expected);
        }
    }

    #[test]
    fn destaques_usam_indice_e_limitam_pagina_grande() {
        let db = sample();
        let conn = db.conn();
        let size = if cfg!(debug_assertions) {
            1000
        } else {
            100_000
        };
        conn.execute("WITH RECURSIVE n(i) AS (VALUES(3) UNION ALL SELECT i+1 FROM n WHERE i<?1)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at,rating,play_count,last_played_at)
            SELECT i,1,i,1,1,'x',1,'Faixa',5000,'wav',0,0,80,i,i FROM n",[size]).unwrap();
        let plan:String=conn.query_row("EXPLAIN QUERY PLAN SELECT id FROM tracks WHERE is_missing=0 AND rating IS NOT NULL ORDER BY rating DESC,id LIMIT 8",[],|r|r.get(3)).unwrap();
        assert!(plan.contains("idx_home_rating"));
        for _ in 0..2 {
            let start = std::time::Instant::now();
            for source in [
                Collection::RecentlyPlayed,
                Collection::TopTracks,
                Collection::Rated,
            ] {
                let (count, rows) = page(conn, &source, "", 8, 0).unwrap();
                assert_eq!((count, rows.len()), (size - 2, 8));
            }
            eprintln!("três consultas {size} {:?}", start.elapsed());
        }
    }

    #[test]
    fn pagina_inclui_dados_opcionais_sem_duplicar_faixas() {
        let db = sample();
        let conn = db.conn();
        conn.execute_batch("UPDATE tracks SET sample_rate=44100,bitrate_kbps=192,play_count=4,last_played_at=10 WHERE id=1;
            INSERT INTO genres VALUES(1,'Rock','rock'),(2,'Jazz','jazz');
            INSERT INTO track_genres(track_id,genre_id) VALUES(1,1),(1,2);").unwrap();
        let (_, rows) = page(conn, &Collection::TopTracks, "", 1, 0).unwrap();
        let row = &rows[0];
        assert_eq!(row.genre.as_deref(), Some("Jazz, Rock"));
        assert_eq!(
            (row.bitrate_kbps, row.sample_rate, row.play_count),
            (Some(192), Some(44100), 4)
        );
        assert!(row.last_played_local.is_some());
    }

    #[test]
    fn secoes_da_home_omitem_ausentes_e_valores_nulos() {
        let db = sample();
        let conn = db.conn();
        for source in [
            Collection::RecentlyPlayed,
            Collection::TopTracks,
            Collection::Rated,
        ] {
            assert_eq!(page(conn, &source, "", 8, 0).unwrap().0, 0);
        }
        conn.execute_batch(
            "UPDATE tracks SET rating=0,play_count=2,last_played_at=20 WHERE id=1;
            UPDATE tracks SET rating=80,play_count=1,last_played_at=50 WHERE id=2;",
        )
        .unwrap();
        for (source, first) in [
            (Collection::RecentlyPlayed, 2),
            (Collection::TopTracks, 1),
            (Collection::Rated, 2),
        ] {
            let (n, rows) = page(conn, &source, "", 1, 0).unwrap();
            assert_eq!((n, rows.len(), rows[0].track.id), (2, 1, first));
            assert_ne!(page(conn, &source, "", 1, 1).unwrap().1[0].track.id, first);
        }
        assert_eq!(
            directory(conn, &Directory::TopArtists, "", 1, 0).unwrap().1[0].id,
            1
        );
        conn.execute("UPDATE tracks SET is_missing=1 WHERE id=2", [])
            .unwrap();
        assert_eq!(
            directory(conn, &Directory::RecentAlbums, "", 4, 0)
                .unwrap()
                .0,
            1
        );
        assert_eq!(
            directory(conn, &Directory::RecentPlaylists, "", 4, 0)
                .unwrap()
                .0,
            0
        );
    }

    #[test]
    fn albuns_homonimos_discos_e_numero_ausente() {
        let db = sample();
        let conn = db.conn();
        let (n, albums) = directory(conn, &Directory::Albums, "", 1, 1).unwrap();
        assert_eq!((n, albums[0].id), (2, 2));
        conn.execute(
            "UPDATE tracks SET album_id=1,disc_number=3,track_number=1 WHERE id=2",
            [],
        )
        .unwrap();
        let (n, items) = page(conn, &Collection::Album(1), "", 1, 0).unwrap();
        assert_eq!(
            (n, items[0].track.id, items[0].artist_id, items[0].album_id),
            (2, 1, Some(1), Some(1))
        );
        conn.execute("UPDATE tracks SET disc_number=1", []).unwrap();
        assert_eq!(
            page(conn, &Collection::Album(1), "", 1, 0).unwrap().1[0]
                .track
                .id,
            2
        );
    }

    #[test]
    fn creditos_nao_duplicam_faixas_e_separam_participacoes() {
        let db = sample();
        let conn = db.conn();
        assert_eq!(directory(conn, &Directory::Artists, "", 1, 1).unwrap().0, 2);
        let (_, albums) = directory(conn, &Directory::Discography(1), "", 10, 0).unwrap();
        assert_eq!(albums.len(), 2);
        assert!(albums[1].description.starts_with("Participação"));
        let (count, items) = page(conn, &Collection::Artist(1), "", 1, 1).unwrap();
        assert_eq!((count, items[0].track.id), (2, 1));
    }
}
