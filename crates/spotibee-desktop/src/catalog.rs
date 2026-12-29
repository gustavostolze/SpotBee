use std::ops::Range;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, Context};
use spotibee_core::{
    AppConfig, Collection, Directory, Entry, LibraryService, LibraryTrack, Result, TrackDetail,
};

use crate::playlists::{Lists, Task, Update};

const PAGE: usize = 256;

enum Request {
    Rate(i64, Option<u8>),
    Playlist(Task),
    Tree(i64, String, usize),
    Page {
        query: String,
        directory: Option<Directory>,
        source: Collection,
        offset: usize,
        count: Option<usize>,
    },
    Detail {
        id: i64,
        played: bool,
    },
}

enum Reply {
    Rated(i64, Option<u8>),
    Playlist(Result<Update>),
    Tree(Tree),
    Page(Result<Page>),
    Detail(i64, Result<Option<Box<TrackDetail>>>),
    Warning(String),
    Unavailable(String),
}

#[derive(Default)]
struct Page {
    header: Option<(spotibee_core::PlaylistSummary, Vec<std::path::PathBuf>)>,
    count: usize,
    offset: usize,
    rows: Vec<LibraryTrack>,
    entries: Vec<Entry>,
}

impl Page {
    fn read(
        library: &LibraryService,
        query: &str,
        directory: Option<&Directory>,
        source: &Collection,
        offset: usize,
        count: Option<usize>,
    ) -> Result<Self> {
        if let Some(kind) = directory {
            let (count, entries) = library.directory_page(kind, query, PAGE, offset)?;
            return Ok(Self {
                count,
                offset,
                entries,
                ..Default::default()
            });
        }
        if !matches!(source, Collection::Tracks) {
            let header = if let Collection::Playlist(id) = source {
                match library.playlist_by_id(*id)? {
                    Some(info) => Some((info, library.playlist_covers(*id)?)),
                    None => return Err(spotibee_core::SpotibeeError::NotFound("playlist".into())),
                }
            } else {
                None
            };
            let (count, rows) = library.collection_page(source, query, PAGE, offset)?;
            return Ok(Self {
                header,
                count,
                offset,
                rows,
                ..Default::default()
            });
        }
        let rows = library.track_page(query, PAGE, offset)?;
        let count = match count {
            Some(n) => n,
            None if rows.len() < PAGE => rows.len(),
            None => library.count_tracks(query)?,
        };
        Ok(Self {
            count,
            offset,
            rows,
            ..Default::default()
        })
    }

    fn needs_page(&self, visible: Range<usize>) -> Option<usize> {
        let end = self.offset + self.rows.len().max(self.entries.len());
        let near_start = self.offset > 0 && visible.start < self.offset + PAGE / 8;
        let near_end = end < self.count && visible.end + PAGE / 8 > end;
        if near_start || near_end {
            let offset = visible
                .start
                .saturating_sub(PAGE / 2)
                .min(self.count.saturating_sub(PAGE));
            return (offset != self.offset).then_some(offset);
        }
        None
    }
}

#[derive(Default)]
pub struct Tree {
    pub path: String,
    pub offset: usize,
    pub count: usize,
    pub entries: Vec<Entry>,
}

#[derive(Default, Clone)]
pub struct View {
    pub root: String,
    pub global: bool,
    pub local: bool,
    pub title: String,
    pub directory: Option<Directory>,
    pub source: Collection,
    pub query: String,
    pub selected: Option<(usize, spotibee_core::TrackSummary)>,
    pub scroll: f32,
}

#[derive(Default)]
struct History {
    back: std::collections::VecDeque<View>,
    forward: Vec<View>,
}

pub struct Catalog {
    pub show_rating: bool,
    pub lists: Lists,
    pub tree: Tree,
    pub recursive: bool,
    pub view: View,
    history: History,
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    page: Page,
    first: Option<spotibee_core::TrackSummary>,
    revision: u64,
    pending: Option<u64>,
    refresh_at: Option<Instant>,

    pub last_click: Option<egui::Id>,
    pub reset_scroll: bool,
    pub detail: Option<Box<TrackDetail>>,
    detail_id: Option<i64>,
    pub error: Option<String>,
    pub warning: Option<String>,
}

impl Catalog {
    pub fn new(config: AppConfig, ctx: Context) -> std::io::Result<Self> {
        let (requests, input) = mpsc::channel();
        let (output, replies) = mpsc::channel();
        thread::Builder::new()
            .name("spotibee-catalog".into())
            .spawn(move || {
                let send = |reply| {
                    let _ = output.send(reply);
                    ctx.request_repaint();
                };
                let library = match LibraryService::open(&config) {
                    Ok(library) => library,
                    Err(err) => return send(Reply::Unavailable(err.to_string())),
                };
                for request in input {
                    match request {
                        Request::Rate(id, rating) => match library.set_rating(id, rating) {
                            Ok(()) => send(Reply::Rated(id, rating)),
                            Err(error) => send(Reply::Warning(error.to_string())),
                        },
                        Request::Playlist(task) => send(Reply::Playlist(task.run(&library))),
                        Request::Tree(id, path, offset) => {
                            match library.directory_page(
                                &Directory::Folders(id, path.clone()),
                                "",
                                32,
                                offset,
                            ) {
                                Ok((count, entries)) => send(Reply::Tree(Tree {
                                    path,
                                    entries,
                                    count,
                                    offset,
                                })),
                                Err(e) => send(Reply::Warning(e.to_string())),
                            }
                        }
                        Request::Page {
                            query,
                            directory,
                            source,
                            offset,
                            count,
                        } => {
                            let result = Page::read(
                                &library,
                                &query,
                                directory.as_ref(),
                                &source,
                                offset,
                                count,
                            );
                            let prepare = directory.is_none()
                                && source == Collection::Tracks
                                && offset == 0
                                && !query.trim().is_empty()
                                && result.as_ref().is_ok_and(|page| page.count > PAGE);
                            send(Reply::Page(result));
                            if prepare && let Err(err) = library.prepare_search(&query) {
                                send(Reply::Warning(err.to_string()));
                            }
                        }
                        Request::Detail { id, played } => {
                            if played && let Err(err) = library.record_track_played(id) {
                                send(Reply::Warning(err.to_string()));
                            }
                            send(Reply::Detail(
                                id,
                                library.get_track_detail(id).map(|d| d.map(Box::new)),
                            ));
                        }
                    }
                }
            })?;
        let mut catalog = Self::connect(requests, replies);
        catalog.list_page(0);
        Ok(catalog)
    }

    fn connect(requests: Sender<Request>, replies: Receiver<Reply>) -> Self {
        Self {
            show_rating: true,
            lists: Lists::default(),
            requests,
            replies,
            page: Page::default(),
            first: None,
            revision: 0,
            pending: None,
            refresh_at: Some(Instant::now()),
            view: View::default(),
            tree: Tree::default(),
            recursive: true,
            history: History::default(),
            last_click: None,
            reset_scroll: true,
            detail: None,
            detail_id: None,
            error: None,
            warning: None,
        }
    }

    pub fn rate(&mut self, id: i64, rating: Option<u8>) {
        self.send(Request::Rate(id, rating));
    }

    pub fn playlist(&mut self, task: Task) {
        self.lists.busy = true;
        self.lists.error = None;
        self.send(Request::Playlist(task));
    }

    pub fn list_page(&mut self, offset: usize) {
        self.lists.offset = offset;
        self.playlist(Task::List(
            self.lists.query.clone(),
            offset,
            self.lists.track,
        ));
    }

    pub fn picker(&mut self, dialog: bool, track: Option<i64>) {
        self.lists = Lists {
            dialog,
            track,
            ..Default::default()
        };
        self.list_page(0);
    }

    pub fn header(&self) -> Option<&(spotibee_core::PlaylistSummary, Vec<std::path::PathBuf>)> {
        self.page.header.as_ref()
    }

    pub fn first(&self) -> Option<&spotibee_core::TrackSummary> {
        self.first.as_ref()
    }

    pub fn count(&self) -> usize {
        self.page.count
    }

    pub fn loading(&self) -> bool {
        self.refresh_at.is_some() || self.pending.is_some()
    }

    pub fn entry(&self, index: usize) -> Option<&Entry> {
        self.page.entries.get(index.checked_sub(self.page.offset)?)
    }

    pub fn row(&self, index: usize) -> Option<&LibraryTrack> {
        self.page.rows.get(index.checked_sub(self.page.offset)?)
    }

    pub fn visit(&mut self, view: View) {
        self.history.forward.clear();
        if self.history.back.len() >= 64 {
            self.history.back.pop_front();
        }
        self.history.back.push_back(std::mem::take(&mut self.view));
        self.restore(view);
    }

    pub fn can_move(&self, forward: bool) -> bool {
        if forward {
            !self.history.forward.is_empty()
        } else {
            !self.history.back.is_empty()
        }
    }

    pub fn navigate(&mut self, forward: bool) {
        if forward {
            if let Some(view) = self.history.forward.pop() {
                self.history.back.push_back(std::mem::take(&mut self.view));
                self.restore(view);
            }
        } else if let Some(view) = self.history.back.pop_back() {
            self.history.forward.push(std::mem::take(&mut self.view));
            self.restore(view);
        }
    }

    fn restore(&mut self, view: View) {
        self.refresh(Duration::ZERO);
        self.view = view;
        self.tree = Tree::default();
        self.tree_page(0);
    }

    pub fn tree_page(&mut self, offset: usize) {
        if let Collection::Folder(id, path, _) = &self.view.source {
            self.send(Request::Tree(*id, path.clone(), offset));
        }
    }

    pub fn refresh(&mut self, delay: Duration) {
        self.view.scroll = 0.;
        self.revision += 1;
        self.refresh_at = Some(Instant::now() + delay);
        self.view.selected = None;
        self.last_click = None;
        self.reset_scroll = true;
        self.page = Page::default();
        self.first = None;
        self.error = None;
    }

    pub fn show_detail(&mut self, id: i64, played: bool) {
        self.warning = None;
        self.detail_id = Some(id);
        self.detail = None;
        self.send(Request::Detail { id, played });
    }

    fn send(&mut self, request: Request) {
        if self.requests.send(request).is_err() {
            self.error = Some("Conexão com a biblioteca encerrada.".into());
            self.pending = None;
        }
    }

    // Uma consulta por vez. Rolagem e digitação rápidas não acumulam páginas.
    pub fn visible(&mut self, range: Range<usize>) {
        if !self.loading()
            && self.error.is_none()
            && let Some(offset) = self.page.needs_page(range)
        {
            self.pending = Some(self.revision);
            self.send(Request::Page {
                query: self.view.query.clone(),
                directory: self.view.directory.clone(),
                source: self.view.source.clone(),
                offset,
                count: Some(self.count()),
            });
        }
    }

    pub fn poll(&mut self, ctx: &Context) {
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Rated(id, rating) => {
                    for item in &mut self.page.rows {
                        if item.track.id == id {
                            item.rating = rating;
                        }
                    }
                    if let Some(detail) = &mut self.detail
                        && detail.id == id
                    {
                        detail.rating = rating;
                    }
                }
                Reply::Playlist(result) => {
                    if !self.lists.dialog
                        && let Err(error) = &result
                    {
                        self.warning = Some(error.to_string());
                    }
                    if self.lists.apply(result) {
                        if matches!(
                            self.view.source,
                            Collection::Playlist(_) | Collection::Favorites
                        ) || matches!(self.view.directory, Some(Directory::Playlists))
                        {
                            let scroll = self.view.scroll;
                            self.refresh(Duration::ZERO);
                            self.view.scroll = scroll;
                        }
                        self.picker(false, None);
                        ctx.request_repaint();
                    }
                }
                Reply::Tree(tree) => {
                    if matches!(&self.view.source,Collection::Folder(_,path,_) if path==&tree.path)
                    {
                        self.tree = tree;
                    }
                }
                Reply::Page(page) => {
                    if self.pending.take() == Some(self.revision) {
                        match page {
                            Ok(page) => {
                                if page.offset == 0 {
                                    self.first = page.rows.first().map(|row| row.track.clone());
                                }
                                if let Some((info, _)) = &page.header {
                                    self.view.title = info.name.clone();
                                }
                                self.page = page;
                            }
                            Err(err) => self.error = Some(err.to_string()),
                        }
                    }
                }
                Reply::Detail(id, detail) => {
                    if Some(id) == self.detail_id {
                        match detail {
                            Ok(detail) => self.detail = detail,
                            Err(err) => self.warning = Some(err.to_string()),
                        }
                    }
                }
                Reply::Warning(message) => self.warning = Some(message),
                Reply::Unavailable(message) => {
                    self.refresh_at = None;
                    self.error = Some(message);
                    self.pending = None;
                }
            }
        }
        if let Some(deadline) = self.refresh_at
            && self.pending.is_none()
        {
            if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(delay);
            } else {
                self.refresh_at = None;
                self.pending = Some(self.revision);
                self.send(Request::Page {
                    query: self.view.query.clone(),
                    directory: self.view.directory.clone(),
                    source: self.view.source.clone(),
                    offset: 0,
                    count: None,
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn descarta_busca_obsoleta_e_consulta_apenas_o_ultimo_texto() {
        let ctx = Context::default();
        let (tx, input) = mpsc::channel();
        let (output, rx) = mpsc::channel();
        let mut catalog = Catalog::connect(tx, rx);
        catalog.poll(&ctx);
        assert!(matches!(input.try_recv(), Ok(Request::Page { .. })));
        for query in ["a", "ab", "abc"] {
            catalog.view.query = query.into();
            catalog.refresh(Duration::ZERO);
            catalog.poll(&ctx);
        }
        assert!(input.try_recv().is_err());
        output
            .send(Reply::Page(Ok(Page {
                count: 100_000,
                ..Page::default()
            })))
            .unwrap();
        catalog.poll(&ctx);
        assert_eq!(catalog.count(), 0);
        assert!(
            matches!(input.try_recv(), Ok(Request::Page { query, offset: 0, count: None,.. }) if query == "abc")
        );
        output.send(Reply::Page(Ok(Page::default()))).unwrap();
        catalog.poll(&ctx);
        assert!(!catalog.loading());
    }

    #[test]
    fn play_mantem_primeiro_resultado_fora_da_pagina_e_limpa_ao_buscar() {
        let ctx = Context::default();
        let (tx, _input) = mpsc::channel();
        let (output, rx) = mpsc::channel();
        let mut catalog = Catalog::connect(tx, rx);
        catalog.poll(&ctx);
        let row = LibraryTrack {
            rating: None,
            occurrence_id: None,
            added_local: None,
            artist_id: Some(5),
            album_id: Some(8),
            artwork_cache_path: None,
            track: spotibee_core::TrackSummary {
                id: 77,
                path: "A.wav".into(),
                title: "A".into(),
                artist: None,
                album: None,
                track_number: None,
                disc_number: 1,
                year: None,
                duration_ms: 5000,
                codec: "wav".into(),
                is_missing: false,
            },
        };
        output
            .send(Reply::Page(Ok(Page {
                rows: vec![row],
                offset: 0,
                count: 100_000,
                ..Default::default()
            })))
            .unwrap();
        catalog.poll(&ctx);
        catalog.visible(95000..95011);
        output
            .send(Reply::Page(Ok(Page {
                offset: 94900,
                count: 100_000,
                rows: vec![],
                ..Default::default()
            })))
            .unwrap();
        catalog.poll(&ctx);
        assert!(catalog.row(0).is_none());
        assert_eq!(catalog.first().unwrap().id, 77);
        catalog.refresh(Duration::ZERO);
        assert!(catalog.first().is_none());
    }

    #[test]
    fn historico_limitado_restaura_deslocamento_e_descarta_futuro() {
        let mut c = Catalog::connect(mpsc::channel().0, mpsc::channel().1);
        for n in 0..1000 {
            c.visit(View {
                query: n.to_string(),
                scroll: n as f32 * 51.,
                ..Default::default()
            });
        }
        assert_eq!(c.history.back.len(), 64);
        c.navigate(false);
        assert_eq!(c.view.query, "998");
        assert_eq!(c.view.scroll, 998. * 51.);
        c.navigate(true);
        assert_eq!(c.view.query, "999");
        c.navigate(false);
        c.visit(View::default());
        assert!(!c.can_move(true));
    }

    #[test]
    fn salto_de_rolagem_solicita_uma_janela_limitada() {
        let page = Page {
            count: 100_000,
            offset: 8_000,
            ..Page::default()
        };
        assert_eq!(page.needs_page(0..11), Some(0));
        assert_eq!(page.needs_page(99_989..100_000), Some(100_000 - PAGE));
        assert_eq!(page.needs_page(50_000..50_011), Some(50_000 - PAGE / 2));
    }
}
