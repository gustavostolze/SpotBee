#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use slint::{Image, Model, ModelRc, ModelTracker, SharedPixelBuffer, VecModel};
use spotibee_demo::*;
use std::{cell::RefCell, rc::Rc};

slint::slint! { #[edition = "1.19"] export { MainWindow, Entry } from "src/ui.slint"; }

fn entry(id: usize) -> Entry {
    let s = song(id);
    Entry {
        uid: id as i32,
        title: s.title.into(),
        artist: s.artist.into(),
        album: s.album.into(),
        duration: clock(s.seconds).into(),
        cover: s.cover as i32,
    }
}

struct Rows(View);
impl Model for Rows {
    type Data = Entry;
    fn row_count(&self) -> usize {
        self.0.count()
    }
    fn row_data(&self, index: usize) -> Option<Entry> {
        self.0.id(index).map(entry)
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &()
    }
}

fn list(ui: &MainWindow, demo: &Demo) {
    ui.set_tracks(ModelRc::new(Rows(demo.view.clone())));
    let n = demo.view.count();
    let num = if n >= 1000 {
        format!("{}.{:03}", n / 1000, n % 1000)
    } else {
        n.to_string()
    };
    ui.set_count_label(format!("{num} faixas").into());
}

fn sync(ui: &MainWindow, demo: &Demo, changed: bool) {
    if changed {
        ui.set_now(entry(demo.current));
        ui.set_queue(ModelRc::new(VecModel::from(
            (1..=4).map(|i| entry(demo.upcoming(i))).collect::<Vec<_>>(),
        )));
    }
    ui.set_favorite(demo.favorite());
    ui.set_playing(demo.playing);
    ui.set_volume(demo.volume);
    ui.set_elapsed(clock(demo.elapsed).into());
    ui.set_progress(demo.elapsed as f32 / song(demo.current).seconds as f32);
    ui.set_error_message(demo.error.as_str().into());
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ui = MainWindow::new()?;
    let images = art::assets()?
        .into_iter()
        .map(|image| {
            Image::from_rgba8_premultiplied(SharedPixelBuffer::clone_from_slice(
                image.data(),
                image.width(),
                image.height(),
            ))
        })
        .collect::<Vec<_>>();
    ui.set_assets(ModelRc::new(VecModel::from(images)));
    ui.set_sections(ModelRc::new(VecModel::from(
        NAV.map(slint::SharedString::from).to_vec(),
    )));
    let demo = Rc::new(RefCell::new(Demo::new()?));
    ui.set_benchmark(demo.borrow().benchmark.is_some());
    list(&ui, &demo.borrow());
    sync(&ui, &demo.borrow(), true);

    let handle = ui.as_weak();
    let state = demo.clone();
    ui.on_filter(move |section, query| {
        if let Some(ui) = handle.upgrade() {
            let mut demo = state.borrow_mut();
            demo.filter(section as usize, &query);
            list(&ui, &demo);
        }
    });
    let handle = ui.as_weak();
    let update = move |action: Option<Action>| {
        if let Some(ui) = handle.upgrade() {
            let mut demo = demo.borrow_mut();
            let before = demo.current;
            if let Some(a) = action {
                demo.act(a);
            } else {
                match demo.step() {
                    Step::Scroll(offset) => ui.invoke_scroll_to(offset),
                    Step::Finish => {
                        let _ = slint::quit_event_loop();
                    }
                    _ => (),
                }
                demo.tick();
            }
            if matches!(action, Some(Action::Favorite)) && demo.section == 1 {
                list(&ui, &demo);
            }
            sync(
                &ui,
                &demo,
                before != demo.current || matches!(action, Some(Action::Select(_))),
            );
        }
    };
    let play = update.clone();
    ui.on_transport(move |i| {
        play(Some(
            [Action::Previous, Action::Play, Action::Next][i as usize],
        ))
    });
    let row = update.clone();
    ui.on_select_row(move |i| row(Some(Action::Select(i as usize))));
    let next = update.clone();
    ui.on_select_next(move |i| next(Some(Action::Upcoming(i as usize))));
    let favorite = update.clone();
    ui.on_toggle_favorite(move || favorite(Some(Action::Favorite)));
    let volume = update.clone();
    ui.on_change_volume(move |value| volume(Some(Action::Volume(value))));
    let seek = update.clone();
    ui.on_seek(move |value| seek(Some(Action::Seek(value))));
    ui.on_tick(move || update(None));
    ui.run()?;
    Ok(())
}
