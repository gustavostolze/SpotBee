use std::ops::Range;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, Context};
use spotibee_core::{
    AppConfig, AudioClient, Collection, Directory, Entry, EqCurve, GainMode, LibraryService,
    LibraryTrack, PresetKey, Result, SortKey, TrackDetail, TrackOrder,
};

use crate::playlists::{Lists, Task, Update};

const PAGE: usize = 256;

pub(crate) enum PresetEdit {
    Create(String, EqCurve),
    Rename(PresetKey, String),
    Duplicate(PresetKey, String),
    Save(PresetKey),
    Delete(PresetKey),
}

impl PresetEdit {
    pub(crate) fn run(self, lib: &LibraryService) -> spotibee_core::Result<Option<PresetKey>> {
        Ok(Some(
            match self {
                Self::Create(name, curve) => lib.create_preset(&name, curve)?,
                Self::Rename(key, name) => lib.rename_preset(key, &name)?,
                Self::Duplicate(key, name) => lib.duplicate_preset(key, &name)?,
                Self::Save(key) => lib.save_preset(AudioClient::Desktop, key)?,
                Self::Delete(key) => {
                    lib.delete_preset(key)?;
                    return Ok(None);
                }
            }
            .key,
        ))
    }
}

enum Request {
    Sidebar(u64, usize),
    Covers(u64, i64),
    Smart(crate::smart::Task),
    Devices,
    Preset(PresetEdit),
    Options(bool, usize),
    Revision,
    CheckSmart(i64, spotibee_core::ViewRevision),
    Equalizer(Option<spotibee_core::EqAction>, usize),
    Gain(GainMode),
    Freeze(Box<spotibee_core::Batch>, spotibee_core::ViewRevision),
    Home(crate::home::Task),
    Remember(Option<i64>, Option<TrackOrder>),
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
    Detail(i64),
}

enum Reply {
    Sidebar(u64, Result<Update>),
    Covers(u64, i64, Vec<std::path::PathBuf>),
    Smart(Result<crate::smart::Update>),
    Devices(Result<Vec<spotibee_core::OutputDevice>>),
    Preset(Result<Option<spotibee_core::PresetKey>>),
    Options(bool, usize, Result<Vec<String>>),
    Revision(Result<spotibee_core::ViewRevision>),
    Current(i64, spotibee_core::ViewRevision, Result<bool>),
    Equalizer(
        spotibee_core::EqPreference,
        spotibee_core::PresetPage,
        usize,
    ),
    Gain(GainMode),
    Home(Result<crate::home::Update>),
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
    revision: Option<spotibee_core::ViewRevision>,
    projection: spotibee_core::Selection,
    order: Option<TrackOrder>,
    albums: Vec<Entry>,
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
            let header = if let Collection::Playlist(id) = source.base() {
                match library.playlist_by_id(*id)? {
                    Some(info) => Some((info, library.playlist_covers(*id)?)),
                    None => return Err(spotibee_core::SpotibeeError::NotFound("playlist".into())),
                }
            } else {
                None
            };
            let order = match source {
                Collection::Playlist(id) => library.playlist_order(Some(*id))?,
                Collection::Favorites => library.playlist_order(None)?,
                _ => source.order(),
            };
            let (count, rows) =
                library.collection_page(&source.ordered(order), query, PAGE, offset)?;
            return Ok(Self {
                albums: match source.base() {
                    Collection::Artist(id) if offset + rows.len() >= count => {
                        library
                            .directory_page(&Directory::Discography(*id), "", 4, 0)?
                            .1
                    }
                    _ => Vec::new(),
                },
                header,
                order,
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
    pub home: bool,
    pub filter: usize,
    pub facets: spotibee_core::Facets,
    pub order: Option<TrackOrder>,
    pub root: String,
    pub global: bool,
    pub local: bool,
    pub title: String,
    pub directory: Option<Directory>,
    pub source: Collection,
    pub query: String,
    pub selection: spotibee_core::Selection,
    pub anchor: Option<usize>,
    pub selected: Option<(usize, spotibee_core::TrackSummary)>,
    pub scroll: f32,
}

impl View {
    pub fn ordered_source(&self) -> Collection {
        if self.local && self.source == Collection::Tracks && !self.query.trim().is_empty() {
            Collection::LocalTracks.ordered(self.order)
        } else {
            self.source.ordered(self.order)
        }
        .filtered(self.facets.clone())
    }

    pub fn effective_order(&self) -> Option<TrackOrder> {
        self.order.or_else(|| {
            let key = match self.source {
                Collection::Playlist(_) => return None,
                Collection::Album(_) => SortKey::Disc,
                Collection::Rated => SortKey::Rating,
                Collection::RecentlyPlayed => SortKey::LastPlayed,
                Collection::TopTracks => SortKey::Plays,
                Collection::Favorites => SortKey::Added,
                Collection::Tracks
                    if !self.local && self.query.chars().any(char::is_alphanumeric) =>
                {
                    SortKey::Relevance
                }
                _ => SortKey::Title,
            };
            Some(TrackOrder {
                key,
                descending: matches!(
                    key,
                    SortKey::Added | SortKey::Rating | SortKey::LastPlayed | SortKey::Plays
                ),
            })
        })
    }
}

#[derive(Default)]
struct History {
    back: std::collections::VecDeque<View>,
    forward: Vec<View>,
}

pub struct Catalog {
    pub smart: Option<crate::smart::Editor>,
    pub smart_busy: bool,
    pub eq: Option<spotibee_core::EqSettings>,
    pub devices: Option<Vec<spotibee_core::OutputDevice>>,
    pub saved_preset: Option<Option<spotibee_core::PresetKey>>,
    pub saving_preset: bool,
    pub eq_label: String,
    pub presets: spotibee_core::PresetPage,
    pub preset_offset: usize,
    pub gain: Option<GainMode>,
    pub home: crate::home::Home,
    pub options: [Option<(usize, Vec<String>)>; 2],
    pub start: Option<(Collection, spotibee_core::TrackSummary, usize, usize)>,
    pub lists: Lists,
    pub sidebar: Lists,
    side_generation: u64,
    side_images: std::collections::HashMap<i64, Vec<std::path::PathBuf>>,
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
    check_smart: Option<Instant>,
    checking: bool,
    focused: bool,
    pub changed: bool,
    selected_ids: Vec<(i64, Option<i64>)>,

    pub last_click: Option<egui::Id>,
    pub reset_scroll: bool,
    pub detail: Option<Box<TrackDetail>>,
    pub inspection: Option<Inspection>,
    detail_id: Option<i64>,
    pub error: Option<String>,
    pub warning: Option<String>,
}

pub struct Inspection {
    pub id: i64,
    pub detail: Option<Box<TrackDetail>>,
    pub error: Option<String>,
}

impl Catalog {
    pub fn load_options(&mut self, formats: bool, offset: usize) {
        self.options[usize::from(formats)] = None;
        self.send(Request::Options(formats, offset));
    }

    pub fn inspect(&mut self, id: i64) {
        self.inspection = Some(Inspection {
            id,
            detail: None,
            error: None,
        });
        self.send(Request::Detail(id));
    }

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
                match library.gain_preference(AudioClient::Desktop) {
                    Ok(mode) => send(Reply::Gain(mode)),
                    Err(e) => send(Reply::Warning(format!("{e} Usando ReplayGain desligado."))),
                }
                let equalizer = |action, offset| {
                    let pref = match action {
                        Some(action) => library.configure_eq(AudioClient::Desktop, action),
                        None => library.eq_preference(AudioClient::Desktop),
                    };
                    match pref {
                        Ok(pref) => {
                            let page = library.presets(offset).unwrap_or_else(|e| {
                                send(Reply::Warning(e.to_string()));
                                Default::default()
                            });
                            send(Reply::Equalizer(pref, page, offset))
                        }
                        Err(e) => send(Reply::Warning(e.to_string())),
                    }
                };
                equalizer(None, 0);
                for request in input {
                    match request {
                        Request::Smart(task) => send(Reply::Smart(task.run(&library))),
                        Request::Devices => send(Reply::Devices(
                            spotibee_core::PlayerController::output_devices(),
                        )),
                        Request::Preset(edit) => {
                            let result = edit.run(&library);
                            if result.is_ok() {
                                equalizer(None, 0);
                            }
                            send(Reply::Preset(result));
                        }
                        Request::Revision => send(Reply::Revision(library.view_revision())),
                        Request::Equalizer(action, offset) => equalizer(action, offset),
                        Request::CheckSmart(id, revision) => send(Reply::Current(
                            id,
                            revision,
                            library.smart_current(id, revision),
                        )),
                        Request::Gain(mode) => {
                            match library.set_gain_preference(AudioClient::Desktop, mode) {
                                Ok(()) => send(Reply::Gain(mode)),
                                Err(e) => send(Reply::Warning(e.to_string())),
                            }
                        }
                        Request::Freeze(batch, revision) => {
                            if !batch.selection.valid_for(revision)
                                && let Err(e) = library.freeze_batch(&batch, revision)
                            {
                                send(Reply::Warning(e.to_string()));
                            }
                        }
                        Request::Home(task) => send(Reply::Home(task.run(&library))),
                        Request::Remember(id, order) => {
                            if let Err(error) = library.save_playlist_order(id, order) {
                                send(Reply::Warning(error.to_string()));
                            }
                        }
                        Request::Rate(id, rating) => match library.set_rating(id, rating) {
                            Ok(()) => send(Reply::Rated(id, rating)),
                            Err(error) => send(Reply::Warning(error.to_string())),
                        },
                        Request::Sidebar(g, offset) => send(Reply::Sidebar(
                            g,
                            Task::List(String::new(), offset, None).run(&library),
                        )),
                        Request::Covers(g, id) => send(Reply::Covers(
                            g,
                            id,
                            library.playlist_covers(id).unwrap_or_default(),
                        )),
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
                            let result = library.view_revision().and_then(|revision| {
                                let mut page = Page::read(
                                    &library,
                                    &query,
                                    directory.as_ref(),
                                    &source,
                                    offset,
                                    count,
                                )?;
                                if revision == library.view_revision()? {
                                    page.revision = Some(revision);
                                    page.projection =
                                        spotibee_core::Selection::new(page.count, 0..0);
                                } else {
                                    return Err(spotibee_core::SpotibeeError::Busy);
                                }
                                Ok(page)
                            });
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
                        Request::Options(formats, offset) => send(Reply::Options(
                            formats,
                            offset,
                            library.filter_options(formats, offset),
                        )),
                        Request::Detail(id) => {
                            send(Reply::Detail(
                                id,
                                library.get_track_detail(id).map(|d| d.map(Box::new)),
                            ));
                        }
                    }
                }
            })?;
        let mut catalog = Self::connect(requests, replies);
        catalog.view.home = true;
        catalog.home_task(crate::home::Task::Load);
        catalog.sidebar_page(0);
        Ok(catalog)
    }

    fn connect(requests: Sender<Request>, replies: Receiver<Reply>) -> Self {
        Self {
            smart: None,
            smart_busy: false,
            devices: None,
            saved_preset: None,
            saving_preset: false,
            eq: None,
            eq_label: String::new(),
            presets: Default::default(),
            preset_offset: 0,
            gain: None,
            home: Default::default(),
            options: Default::default(),
            start: None,
            lists: Lists::default(),
            sidebar: Default::default(),
            side_generation: 0,
            side_images: Default::default(),
            requests,
            replies,
            page: Page::default(),
            first: None,
            revision: 0,
            pending: None,
            refresh_at: Some(Instant::now()),
            check_smart: None,
            checking: false,
            focused: true,
            changed: false,
            selected_ids: Vec::new(),
            view: View::default(),
            tree: Tree::default(),
            recursive: true,
            history: History::default(),
            last_click: None,
            reset_scroll: true,
            detail: None,
            inspection: None,
            detail_id: None,
            error: None,
            warning: None,
        }
    }

    pub fn smart_task(&mut self, task: crate::smart::Task) {
        if !self.smart_busy {
            self.smart_busy = true;
            self.send(Request::Smart(task));
        }
    }

    pub fn devices(&mut self) {
        self.devices = None;
        self.send(Request::Devices);
    }

    pub fn edit_preset(&mut self, edit: PresetEdit) {
        self.saving_preset = true;
        self.send(Request::Preset(edit));
    }

    pub fn equalizer(&mut self, action: Option<spotibee_core::EqAction>, offset: usize) {
        self.send(Request::Equalizer(action, offset));
    }

    pub fn save_gain(&mut self, mode: GainMode) {
        self.send(Request::Gain(mode));
    }

    pub fn home_task(&mut self, task: crate::home::Task) {
        self.send(Request::Home(task));
    }

    pub fn clear_selection(&mut self) {
        self.selected_ids.clear();
        self.view.selection = Default::default();
        self.view.anchor = None;
        self.view.selected = None;
        self.last_click = None;
    }

    fn range(&self, range: Range<usize>) -> spotibee_core::Selection {
        if self.page.projection.total() == self.count() {
            self.page.projection.range(range)
        } else {
            spotibee_core::Selection::new(self.count(), range)
        }
    }

    fn freeze(&mut self) {
        if let Some(revision) = self.page.revision
            && !self.view.selection.valid_for(revision)
        {
            self.send(Request::Freeze(self.batch(), revision));
        }
    }

    pub fn select_all(&mut self) {
        self.clear_selection();
        self.view.selection = self.range(0..self.count());
        self.view.anchor = Some(0);
        self.freeze();
    }

    pub fn select(
        &mut self,
        index: usize,
        track: spotibee_core::TrackSummary,
        modifiers: egui::Modifiers,
    ) {
        if modifiers.shift {
            let anchor = *self.view.anchor.get_or_insert(index);
            self.view.selection = self.range(anchor.min(index)..anchor.max(index) + 1);
        } else if modifiers.ctrl {
            if self.view.selection.count() == 0 {
                self.view.selection = self.range(0..0);
            }
            self.view.selection.toggle(index);
            self.view.anchor = Some(index);
        } else {
            self.view.selection = self.range(index..index + 1);
            self.view.anchor = Some(index);
        }
        self.freeze();
        self.view.selected = self
            .view
            .selection
            .contains(index)
            .then_some((index, track));
    }

    pub fn batch(&self) -> Box<spotibee_core::Batch> {
        Box::new(spotibee_core::Batch {
            source: self.view.ordered_source(),
            query: self.view.query.clone(),
            selection: self.view.selection.clone(),
        })
    }

    pub fn sort(&mut self, order: Option<TrackOrder>) {
        match self.view.source {
            Collection::Playlist(id) => self.send(Request::Remember(Some(id), order)),
            Collection::Favorites => self.send(Request::Remember(None, order)),
            _ => {}
        }
        self.view.order = order;
        self.refresh(Duration::ZERO);
    }

    pub fn rate(&mut self, id: i64, rating: Option<u8>) {
        self.send(Request::Rate(id, rating));
    }

    pub fn playlist(&mut self, task: Task) {
        self.lists.busy = true;
        self.lists.error = None;
        self.send(Request::Playlist(task));
    }

    pub fn sidebar_page(&mut self, offset: usize) {
        self.side_generation = self.side_generation.wrapping_add(1);
        self.sidebar.offset = offset;
        self.sidebar.entries.clear();
        self.side_images.clear();
        self.send(Request::Sidebar(self.side_generation, offset));
    }

    pub fn side_art(&mut self, id: i64) -> &[std::path::PathBuf] {
        if let std::collections::hash_map::Entry::Vacant(e) = self.side_images.entry(id) {
            e.insert(Vec::new());
            self.send(Request::Covers(self.side_generation, id));
        }
        &self.side_images[&id]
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
            draft: self.lists.draft.wrapping_add(1),
            dialog,
            track,
            ..Default::default()
        };
        self.list_page(0);
    }

    pub fn albums(&self) -> &[Entry] {
        &self.page.albums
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

    fn restore(&mut self, mut view: View) {
        // Ao voltar pelo histórico, recarregar a preferência mais recente da playlist.
        if matches!(view.source, Collection::Playlist(_) | Collection::Favorites) {
            view.order = None;
        }
        self.refresh(Duration::ZERO);
        if view.home {
            self.home_task(crate::home::Task::Load);
        }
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
        self.clear_selection();
        self.reset_scroll = true;
        self.page = Page::default();
        self.first = None;
        self.error = None;
    }

    pub fn show_detail(&mut self, id: i64, played: bool) {
        self.warning = None;
        self.detail_id = Some(id);
        self.detail = None;
        self.send(Request::Detail(id));
        if played
            && self
                .view
                .order
                .is_some_and(|o| matches!(o.key, SortKey::Plays | SortKey::LastPlayed))
        {
            self.refresh_in_place();
        }
    }

    pub fn refresh_in_place(&mut self) {
        let scroll = self.view.scroll;
        self.refresh(Duration::ZERO);
        self.view.scroll = scroll;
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
                source: self.view.ordered_source(),
                offset,
                count: Some(self.count()),
            });
        }
    }

    pub fn check_revision(&mut self, ctx: &Context, completed: bool) {
        let focused = ctx.input(|i| i.focused);
        if completed || (focused && !self.focused && !self.checking) {
            self.checking = true;
            self.send(Request::Revision);
        }
        self.focused = focused;
    }

    fn invalidate_catalog(&mut self) {
        if let Some(target) = &self.inspection {
            self.send(Request::Detail(target.id));
        }
        self.sidebar_page(self.sidebar.offset);
        self.changed = true;
        self.home_task(crate::home::Task::Load);
        self.tree_page(self.tree.offset);
        self.list_page(self.lists.offset);
        let ids = self
            .page
            .rows
            .iter()
            .enumerate()
            .filter(|(i, _)| self.view.selection.contains(i + self.page.offset))
            .map(|(_, row)| (row.track.id, row.occurrence_id))
            .collect::<Vec<_>>();
        let complete = ids.len() == self.view.selection.count();
        self.refresh_in_place();
        if complete {
            self.selected_ids = ids;
        }
    }

    fn restore_selected(&mut self, ids: Vec<(i64, Option<i64>)>) {
        if ids.is_empty() {
            return;
        }
        let mut selection = self.range(0..0);
        for key in ids {
            let Some(i) = self
                .page
                .rows
                .iter()
                .position(|r| (r.track.id, r.occurrence_id) == key)
            else {
                return;
            };
            selection.toggle(self.page.offset + i);
        }
        self.view.anchor = selection.first();
        self.view.selected = self
            .view
            .anchor
            .and_then(|i| self.row(i).map(|r| (i, r.track.clone())));
        self.view.selection = selection;
        self.freeze();
    }

    pub fn poll(&mut self, ctx: &Context) {
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Equalizer(pref, page, offset) => {
                    self.eq_label = pref.label();
                    self.eq = Some(pref.settings);
                    self.presets = page;
                    self.preset_offset = offset;
                }
                Reply::Smart(result) => {
                    use crate::smart::{Editor, Update};
                    self.smart_busy = false;
                    match result {
                        Ok(Update::Loaded(list)) => {
                            self.smart = Some(Editor {
                                key: Some(list.key),
                                name: list.name,
                                draft: list.rule.definition().clone(),
                                ..Default::default()
                            })
                        }
                        Ok(Update::Preview(preview)) => {
                            if let Some(editor) = &mut self.smart {
                                editor.preview = Some(preview);
                                editor.error = None;
                            }
                        }
                        Ok(Update::Saved(id)) => {
                            self.sidebar_page(self.sidebar.offset);
                            self.smart = None;
                            self.home_task(crate::home::Task::Load);
                            self.list_page(0);
                            self.visit(if let Some(id) = id {
                                View {
                                    source: Collection::Playlist(id),
                                    ..Default::default()
                                }
                            } else {
                                View {
                                    home: true,
                                    ..Default::default()
                                }
                            });
                            self.refresh(Duration::ZERO);
                        }
                        Err(err) => {
                            if let Some(editor) = &mut self.smart {
                                editor.error = Some(err.to_string());
                            } else {
                                self.warning = Some(err.to_string());
                            }
                        }
                    }
                }
                Reply::Devices(result) => match result {
                    Ok(devices) => self.devices = Some(devices),
                    Err(err) => {
                        self.devices = Some(Vec::new());
                        self.warning = Some(err.to_string());
                    }
                },
                Reply::Preset(result) => {
                    self.saving_preset = false;
                    match result {
                        Ok(saved) => {
                            self.saved_preset = Some(saved);
                            self.warning = None;
                        }
                        Err(err) => self.warning = Some(err.to_string()),
                    }
                }
                Reply::Revision(result) => {
                    self.checking = false;
                    match result {
                        Ok(revision) if self.page.revision != Some(revision) => {
                            self.invalidate_catalog()
                        }
                        Err(e) => self.warning = Some(e.to_string()),
                        _ => {}
                    }
                }
                Reply::Current(id, revision, result) => {
                    if self.page.revision == Some(revision)
                        && self.view.source.base() == &Collection::Playlist(id)
                    {
                        match result {
                            Ok(false) => self.invalidate_catalog(),
                            Ok(true) => {
                                self.check_smart = Some(Instant::now() + Duration::from_secs(1))
                            }
                            Err(e) => self.warning = Some(e.to_string()),
                        }
                    }
                }
                Reply::Gain(mode) => self.gain = Some(mode),
                Reply::Home(result) => match result {
                    Ok(crate::home::Update::Loaded(home)) => self.home = home,
                    Ok(crate::home::Update::Start(source, track, index, total)) => {
                        self.start = Some((source, track, index, total))
                    }
                    Err(e) => self.warning = Some(e.to_string()),
                },
                Reply::Rated(id, rating) => {
                    if self.view.home {
                        self.home_task(crate::home::Task::Load);
                    }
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
                    if let Some(detail) = self.inspection.as_mut().and_then(|i| i.detail.as_mut())
                        && detail.id == id
                    {
                        detail.rating = rating;
                    }
                    if self.view.facets.rating != spotibee_core::RatingFilter::Any
                        || self.view.order.is_some_and(|o| o.key == SortKey::Rating)
                    {
                        self.refresh_in_place();
                    }
                }
                Reply::Sidebar(g, result) => {
                    if g == self.side_generation {
                        self.sidebar.apply(result);
                        if self.sidebar.entries.is_empty() && self.sidebar.offset > 0 {
                            self.sidebar_page(self.sidebar.offset.saturating_sub(32));
                        }
                    }
                }
                Reply::Covers(g, id, paths) => {
                    if g == self.side_generation {
                        self.side_images.insert(id, paths);
                    }
                }
                Reply::Playlist(result) => {
                    if !self.lists.dialog
                        && let Err(error) = &result
                    {
                        self.warning = Some(error.to_string());
                    }
                    let applied = matches!(result, Ok(Update::Applied));
                    if applied && let Some(id) = self.detail_id {
                        self.show_detail(id, false);
                    }
                    if self.lists.apply(result) {
                        if applied
                            || matches!(
                                self.view.source,
                                Collection::Playlist(_) | Collection::Favorites
                            )
                            || matches!(
                                self.view.directory,
                                Some(Directory::Playlists | Directory::RecentPlaylists)
                            )
                        {
                            self.refresh_in_place();
                        }
                        self.home_task(crate::home::Task::Load);
                        self.sidebar_page(self.sidebar.offset);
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
                                if self.page.revision.is_some()
                                    && self.page.revision != page.revision
                                {
                                    self.invalidate_catalog();
                                    continue;
                                }
                                if page.offset == 0 {
                                    self.first = page.rows.first().map(|row| row.track.clone());
                                }
                                if let Some((info, _)) = &page.header {
                                    self.view.title = info.name.clone();
                                    if info.is_smart {
                                        self.check_smart =
                                            Some(Instant::now() + Duration::from_secs(1));
                                    }
                                }
                                let selected_ids = std::mem::take(&mut self.selected_ids);
                                if self.view.order != page.order
                                    || self.page.revision != page.revision
                                    || (self.view.selection.count() > 0
                                        && self.view.selection.total() != page.count)
                                {
                                    self.clear_selection();
                                }
                                self.view.order = page.order;
                                self.page = page;
                                self.restore_selected(selected_ids);
                            }
                            Err(spotibee_core::SpotibeeError::Busy) => {
                                self.refresh_in_place();
                                self.refresh_at = Some(Instant::now() + Duration::from_millis(150));
                            }
                            Err(err) => self.error = Some(err.to_string()),
                        }
                    }
                }
                Reply::Options(formats, offset, result) => match result {
                    Ok(values) => self.options[usize::from(formats)] = Some((offset, values)),
                    Err(e) => self.warning = Some(e.to_string()),
                },
                Reply::Detail(id, detail) => {
                    if let Some(target) = &mut self.inspection
                        && target.id == id
                    {
                        target.error = match &detail {
                            Ok(Some(d)) if !d.is_missing => None,
                            Ok(_) => Some("Faixa indisponível. Atualize com F5.".into()),
                            Err(error) => Some(error.to_string()),
                        };
                        target.detail = detail.as_ref().ok().and_then(Clone::clone);
                    }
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
        if let Some(deadline) = self.check_smart
            && let Some(revision) = self.page.revision
            && let Some((info, _)) = &self.page.header
            && info.is_smart
        {
            if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(delay);
            } else {
                self.check_smart = None;
                self.send(Request::CheckSmart(info.id, revision));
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
                    source: self.view.ordered_source(),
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
    fn lateral_ignora_capas_atrasadas_sem_mudar_seletor() {
        let (tx, input) = mpsc::channel();
        let (replies, rx) = mpsc::channel();
        let mut c = Catalog::connect(tx, rx);
        c.lists.query = "filtro".into();
        c.sidebar_page(0);
        assert!(matches!(input.try_recv(), Ok(Request::Sidebar(1, 0))));
        assert!(c.side_art(9).is_empty());
        assert!(c.side_art(9).is_empty());
        assert!(matches!(input.try_recv(), Ok(Request::Covers(1, 9))));
        assert!(input.try_recv().is_err());
        c.sidebar_page(32);
        replies
            .send(Reply::Covers(1, 9, vec!["antiga".into()]))
            .unwrap();
        c.poll(&Context::default());
        assert!(c.side_images.is_empty());
        assert_eq!(c.lists.query, "filtro");
        assert_eq!(c.sidebar.offset, 32);
    }

    #[test]
    fn inspecao_ignora_resposta_atrasada_e_nao_segue_a_fila() {
        let (tx, _requests) = mpsc::channel();
        let (replies, rx) = mpsc::channel();
        let mut catalog = Catalog::connect(tx, rx);
        catalog.inspect(2);
        catalog.inspect(3);
        catalog.show_detail(4, true);
        replies.send(Reply::Detail(2, Ok(None))).unwrap();
        let ctx = Context::default();
        catalog.poll(&ctx);
        assert!(catalog.inspection.as_ref().unwrap().error.is_none());
        replies.send(Reply::Detail(3, Ok(None))).unwrap();
        catalog.poll(&ctx);
        assert!(catalog.inspection.as_ref().unwrap().error.is_some());
        assert_eq!(catalog.detail_id, Some(4));
    }

    #[test]
    fn ctrl_a_envia_prova_antes_do_lote_e_preserva_excecoes() {
        let lib = LibraryService::open_in_memory(Default::default()).unwrap();
        let (tx, requests) = mpsc::channel();
        let mut catalog = Catalog::connect(tx, mpsc::channel().1);
        catalog.page = Page {
            count: 100000,
            revision: Some(lib.view_revision().unwrap()),
            projection: spotibee_core::Selection::new(100000, 0..0),
            ..Default::default()
        };
        catalog.select_all();
        catalog.view.selection.toggle(0);
        assert_eq!(catalog.batch().selection.first(), Some(1));
        assert!(
            matches!(requests.try_recv(),Ok(Request::Freeze(batch,_)) if batch.selection.count()==100000)
        );
    }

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
        let row = sample_row();
        output
            .send(Reply::Page(Ok(Page {
                rows: vec![row],
                offset: 0,
                count: 100_000,
                ..Default::default()
            })))
            .unwrap();
        catalog.poll(&ctx);
        let track = catalog.first().unwrap().clone();
        catalog.select(0, track.clone(), egui::Modifiers::NONE);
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
        catalog.select(95000, track.clone(), egui::Modifiers::SHIFT);
        assert_eq!(catalog.view.selection.count(), 95001);
        catalog.select(95000, track, egui::Modifiers::CTRL);
        assert_eq!(catalog.view.selection.count(), 95000);
        assert!(catalog.row(0).is_none());
        assert_eq!(catalog.first().unwrap().id, 77);
        catalog.refresh(Duration::ZERO);
        assert_eq!(catalog.view.selection.count(), 0);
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
    fn sample_row() -> LibraryTrack {
        LibraryTrack {
            genre: None,
            bitrate_kbps: None,
            sample_rate: None,
            play_count: 0,
            last_played_local: None,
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
        }
    }

    #[test]
    fn revisao_identica_preserva_e_troca_revalida_por_ocorrencia() {
        let ctx = Context::default();
        let lib = LibraryService::open_in_memory(Default::default()).unwrap();
        let revision = lib.view_revision().unwrap();
        let (tx, _input) = mpsc::channel();
        let (output, rx) = mpsc::channel();
        let mut c = Catalog::connect(tx, rx);
        c.poll(&ctx);
        let mut row = sample_row();
        row.occurrence_id = Some(81);
        let mut other = sample_row();
        other.occurrence_id = Some(82);
        let send = |rev, rows: Vec<LibraryTrack>| {
            output
                .send(Reply::Page(Ok(Page {
                    revision: Some(rev),
                    count: rows.len(),
                    rows,
                    ..Default::default()
                })))
                .unwrap()
        };
        send(revision, vec![row.clone(), other.clone()]);
        c.poll(&ctx);
        c.select(0, row.track.clone(), egui::Modifiers::NONE);
        output.send(Reply::Revision(Ok(revision))).unwrap();
        c.poll(&ctx);
        assert!(!c.changed);
        assert_eq!(c.view.selection.first(), Some(0));
        lib.create_playlist("Nova", None).unwrap();
        let next = lib.view_revision().unwrap();
        output.send(Reply::Revision(Ok(next))).unwrap();
        c.poll(&ctx);
        assert!(c.changed);
        send(next, vec![other.clone(), row]);
        c.poll(&ctx);
        assert_eq!(c.view.selection.first(), Some(1));
        c.invalidate_catalog();
        c.poll(&ctx);
        send(next, vec![other]);
        c.poll(&ctx);
        assert_eq!(c.view.selection.count(), 0);
    }
}
