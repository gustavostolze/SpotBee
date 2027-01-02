use eframe::egui::{Context, ViewportCommand};
use std::{
    fs::{self, File, TryLockError},
    io,
    net::{Ipv4Addr, UdpSocket},
    path::Path,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

/// A trava pertence ao diretório de dados. O único pedido externo é mostrar a janela.
pub struct Instance {
    _lock: File,
    socket: UdpSocket,
}

impl Instance {
    pub fn acquire(db: &Path) -> io::Result<Option<Self>> {
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(db.with_file_name("desktop.lock"))?;
        let port = db.with_file_name("desktop.port");
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        for _ in 0..10 {
            match lock.try_lock() {
                Ok(()) => {
                    fs::write(&port, socket.local_addr()?.port().to_string())?;
                    return Ok(Some(Self {
                        _lock: lock,
                        socket,
                    }));
                }
                Err(TryLockError::WouldBlock) => {
                    if let Some(port) = fs::read_to_string(&port)
                        .ok()
                        .and_then(|v| v.parse::<u16>().ok())
                    {
                        socket.send_to(b"spotibee:show", (Ipv4Addr::LOCALHOST, port))?;
                        return Ok(None);
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(TryLockError::Error(err)) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "A instância ativa ainda está iniciando",
        ))
    }

    fn listen(&self, events: Events) -> io::Result<()> {
        let listener = self.socket.try_clone()?;
        thread::Builder::new()
            .name("spotibee-activate".into())
            .spawn(move || {
                let mut data = [0u8; 32];
                while let Ok(n) = listener.recv(&mut data) {
                    if &data[..n] == b"spotibee:show" && !events.send(Command::Show) {
                        break;
                    }
                }
            })?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Command {
    Show,
    Quit,
    Tray(bool),
}

#[derive(Clone)]
pub struct Events(Sender<Command>, Context);

impl Events {
    pub fn send(&self, command: Command) -> bool {
        if self.0.send(command).is_err() {
            return false;
        }
        self.1.request_repaint();
        true
    }
}

pub struct Window {
    _instance: Instance,
    _tray: Option<tray::Handle>,
    commands: Receiver<Command>,
    pub available: bool,
    hidden: bool,
    exiting: bool,
}

fn hide_on_close(playing: bool, enabled: bool, available: bool, exiting: bool) -> bool {
    playing && enabled && available && !exiting
}

impl Window {
    pub fn new(instance: Instance, ctx: &Context) -> io::Result<Self> {
        let (tx, commands) = mpsc::channel();
        let events = Events(tx, ctx.clone());
        instance.listen(events.clone())?;
        let tray = tray::start(events);
        Ok(Self {
            _instance: instance,
            _tray: tray,
            commands,
            available: false,
            hidden: false,
            exiting: false,
        })
    }

    pub fn show(&mut self, ctx: &Context) {
        self.hidden = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    pub fn quit(&mut self, ctx: &Context) {
        self.exiting = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    pub fn poll(&mut self, ctx: &Context, playing: bool, enabled: bool) -> bool {
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Command::Show => self.show(ctx),
                Command::Quit => self.quit(ctx),
                Command::Tray(ready) => {
                    self.available = ready;
                    if self.hidden && !ready {
                        self.show(ctx);
                    }
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            if hide_on_close(playing, enabled, self.available, self.exiting) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.hidden = true;
                return false;
            }
            self.exiting = true;
        }
        true
    }
}

fn icon() -> Vec<u8> {
    if let Ok(img) = image::load_from_memory(crate::ui::assets::BEE) {
        return img
            .resize_exact(24, 24, image::imageops::FilterType::Lanczos3)
            .to_rgba8()
            .into_raw();
    }
    let mut data = Vec::with_capacity(24 * 24 * 4);
    for y in 0..24i32 {
        for x in 0..24i32 {
            let (dx, dy) = ((x - 12).abs(), (y - 12).abs());
            let color = if dx > 10 || 2 * dy + dx > 22 {
                [0, 0, 0, 0]
            } else if [(6, 3), (10, 7), (14, 5), (18, 3)]
                .iter()
                .any(|(cx, h)| (cx - 1..=*cx).contains(&x) && dy <= *h)
            {
                [20, 21, 25, 255]
            } else {
                [255, 191, 65, 255]
            };
            data.extend_from_slice(&color);
        }
    }
    data
}

#[cfg(target_os = "linux")]
mod tray {
    use super::*;
    use ksni::blocking::TrayMethods;

    struct Item(Events);
    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "spotibee".into()
        }
        fn title(&self) -> String {
            "SpotBee".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let mut data = icon();
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            vec![ksni::Icon {
                width: 24,
                height: 24,
                data,
            }]
        }
        fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
            self.0.send(Command::Show);
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            [("Mostrar SpotBee", Command::Show), ("Sair", Command::Quit)]
                .into_iter()
                .map(|(label, cmd)| {
                    ksni::menu::StandardItem {
                        label: label.into(),
                        activate: Box::new(move |item: &mut Self, _| {
                            item.0.send(cmd);
                        }),
                        ..Default::default()
                    }
                    .into()
                })
                .collect()
        }
        fn tray_unavailable(&self, _: ksni::Error) -> bool {
            self.0.send(Command::Tray(false))
        }
        fn tray_available(&self) {
            self.0.send(Command::Tray(true));
        }
    }

    pub type Handle = Sender<()>;
    pub fn start(events: Events) -> Option<Handle> {
        let (stop, wait) = mpsc::channel();
        thread::Builder::new()
            .name("spotibee-tray".into())
            .spawn(move || match Item(events.clone()).spawn() {
                Ok(handle) => {
                    events.send(Command::Tray(true));
                    while matches!(
                        wait.recv_timeout(Duration::from_secs(2)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        if handle.is_stopped() {
                            events.send(Command::Tray(false));
                            break;
                        }
                    }
                    handle.shutdown();
                }
                Err(err) => tracing::debug!(error=%err,"Bandeja indisponível"),
            })
            .ok()?;
        Some(stop)
    }
}

#[cfg(target_os = "windows")]
mod tray {
    use super::*;
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem},
    };
    pub type Handle = tray_icon::TrayIcon;
    pub fn start(events: Events) -> Option<Handle> {
        let show = MenuItem::with_id("show", "Mostrar SpotBee", true, None);
        let quit = MenuItem::with_id("quit", "Sair", true, None);
        let menu = Menu::with_items(&[&show, &quit]).ok()?;
        let tray = TrayIconBuilder::new()
            .with_tooltip("SpotBee")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(Icon::from_rgba(icon(), 24, 24).ok()?)
            .build()
            .ok()?;
        events.send(Command::Tray(true));
        let buttons = events.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            buttons.send(if event.id.as_ref() == "quit" {
                Command::Quit
            } else {
                Command::Show
            });
        }));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                events.send(Command::Show);
            }
        }));
        Some(tray)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod tray {
    pub type Handle = ();
    pub fn start(_: super::Events) -> Option<Handle> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fechar_depende_da_bandeja_e_da_reproducao() {
        assert!(hide_on_close(true, true, true, false));
        for args in [
            (false, true, true, false),
            (true, false, true, false),
            (true, true, false, false),
            (true, true, true, true),
        ] {
            assert!(!hide_on_close(args.0, args.1, args.2, args.3));
        }
    }

    #[test]
    fn segunda_instancia_ativa_primeira_e_libera_ao_sair() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("library.db");
        let Some(instance) = Instance::acquire(&db)? else {
            panic!("diretório novo")
        };
        assert!(Instance::acquire(&db)?.is_none());
        instance
            .socket
            .set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut data = [0; 32];
        let n = instance.socket.recv(&mut data)?;
        assert_eq!(&data[..n], b"spotibee:show");
        drop(instance);
        assert!(Instance::acquire(&db)?.is_some());
        Ok(())
    }
}
