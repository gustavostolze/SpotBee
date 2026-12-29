use super::*;
use crate::HomeShortcut;
use rusqlite::params;

impl LibraryService {
    /// Sem preferência explícita, apenas registra uma reprodução.
    pub fn update_shortcut(&self, source: &Collection, pin: Option<bool>) -> Result<()> {
        let (kind, id, path) = match source.base() {
            Collection::Artist(id) => ("artist", *id, ""),
            Collection::Album(id) => ("album", *id, ""),
            Collection::Playlist(id) => ("playlist", *id, ""),
            Collection::Favorites => ("favorites", 0, ""),
            Collection::Folder(id, path, _) => ("folder", *id, path.as_str()),
            _ => return Ok(()),
        };
        let tx = self.db.conn().unchecked_transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO home_shortcuts(kind,entity,path) VALUES(?1,?2,?3)",
            params![kind, id, path],
        )?;
        let key: i64 = tx.query_row(
            "SELECT id FROM home_shortcuts WHERE kind=?1 AND entity=?2 AND path=?3",
            params![kind, id, path],
            |r| r.get(0),
        )?;
        match pin {
            Some(true) => {
                if tx.query_row(
                    "SELECT count(*)>=8 FROM home_shortcuts WHERE pinned IS NOT NULL AND id!=?1",
                    [key],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Err(SpotibeeError::InvalidInput(
                        "Desafixe um dos oito atalhos primeiro".into(),
                    ));
                }
                tx.execute("UPDATE home_shortcuts SET pinned=coalesce(pinned,(SELECT coalesce(max(pinned),-1)+1 FROM home_shortcuts)) WHERE id=?1",[key])?;
            }
            Some(false) => {
                tx.execute(
                    "UPDATE home_shortcuts SET pinned=NULL,recency=NULL WHERE id=?1",
                    [key],
                )?;
            }
            None => {
                tx.execute("UPDATE home_shortcuts SET recency=(SELECT coalesce(max(recency),0)+1 FROM home_shortcuts) WHERE id=?1",[key])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn shortcuts(&self) -> Result<Vec<HomeShortcut>> {
        let mut stmt = self.db.conn().prepare_cached(
            "SELECT h.id,h.kind,h.entity,h.path,h.pinned IS NOT NULL,
                coalesce(p.name,ar.name,al.title,'Favoritas')
            FROM home_shortcuts h
            LEFT JOIN playlists p ON h.kind='playlist' AND p.id=h.entity
            LEFT JOIN artists ar ON h.kind='artist' AND ar.id=h.entity
            LEFT JOIN albums al ON h.kind='album' AND al.id=h.entity
            LEFT JOIN library_roots r ON h.kind='folder' AND r.id=h.entity
            WHERE (h.pinned IS NOT NULL OR h.recency IS NOT NULL)
            AND (h.kind='favorites' OR coalesce(p.id,ar.id,al.id,r.id) IS NOT NULL)
            ORDER BY h.pinned IS NULL,h.pinned,h.recency DESC LIMIT 8",
        )?;
        let rows = stmt.query_map([], |r| {
            let kind: String = r.get(1)?;
            let id = r.get(2)?;
            let mut name = r.get(5)?;
            let source = match kind.as_str() {
                "playlist" => Collection::Playlist(id),
                "artist" => Collection::Artist(id),
                "album" => Collection::Album(id),
                "folder" => {
                    let path: String = r.get(3)?;
                    name = path
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or(&path)
                        .to_owned();
                    Collection::Folder(id, path, true)
                }
                _ => Collection::Favorites,
            };
            Ok(HomeShortcut {
                id: r.get(0)?,
                source,
                name,
                pinned: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn move_shortcut(&self, id: i64, target: i64) -> Result<()> {
        let tx = self.db.conn().unchecked_transaction()?;
        let mut links = self.shortcuts()?;
        let find = |key| {
            links
                .iter()
                .position(|s| s.id == key)
                .ok_or_else(|| SpotibeeError::NotFound("atalho".into()))
        };
        let (from, to) = (find(id)?, find(target)?);
        let link = links.remove(from);
        links.insert(to, link);
        // Fixar até o destino impede que a recência desfaça a escolha.
        for (index, link) in links.iter().enumerate() {
            if index <= to || link.pinned || link.id == id {
                tx.execute(
                    "UPDATE home_shortcuts SET pinned=?1 WHERE id=?2",
                    params![index, link.id],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn oito_atalhos_sem_duplicar_recentes() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        for i in 0..10 {
            let id = lib.create_playlist(&format!("Lista {i}"), None).unwrap();
            lib.update_shortcut(&Collection::Playlist(id), None)
                .unwrap();
        }
        let links = lib.shortcuts().unwrap();
        assert_eq!(links.len(), 8);
        assert_eq!(links[0].source, Collection::Favorites);
        assert_eq!(links[1].name, "Lista 9");
        lib.move_shortcut(links[2].id, links[0].id).unwrap();
        lib.update_shortcut(&links[2].source, None).unwrap();
        assert_eq!(lib.shortcuts().unwrap()[0].name, "Lista 8");
        lib.update_shortcut(&Collection::Favorites, Some(false))
            .unwrap();
        assert!(
            !lib.shortcuts()
                .unwrap()
                .iter()
                .any(|s| s.source == Collection::Favorites)
        );
    }
}
