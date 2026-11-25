use super::*;
use gtk4::{glib, prelude::*};
use std::{
    os::fd::OwnedFd,
    process::{Child, Stdio},
    time::Duration,
};

struct Client(Child);

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn gtk_client() {
    if std::env::var_os("AGENTAPS_TEST_WINDOW").is_none() {
        return;
    }
    gtk4::init().unwrap();
    let entry = gtk4::Entry::new();
    let window = gtk4::Window::builder().title("Input").child(&entry).build();
    let titled = window.clone();
    entry.connect_changed(move |entry| titled.set_title(Some(entry.text().as_str())));
    let events = glib::MainLoop::new(None, false);
    let quit = events.clone();
    window.connect_close_request(move |_| {
        quit.quit();
        glib::Propagation::Proceed
    });
    window.present();
    entry.grab_focus();
    events.run();
}

fn until(updates: &mut watch::Receiver<Presentation>, predicate: impl Fn(&Presentation) -> bool) {
    smol::block_on(smol::future::race(
        async {
            updates.wait_for(|view| predicate(view)).await.unwrap();
        },
        async {
            smol::Timer::after(Duration::from_secs(10)).await;
            panic!("Timed out waiting for the session window");
        },
    ));
}

#[test]
fn local_client_paints_receives_input_resizes_and_closes() {
    let runtime = tempfile::tempdir().unwrap();
    let (host, guest) = UnixStream::pair().unwrap();
    let (send, receive) = channel::channel();
    let (updates, mut rx) = watch::channel(Presentation::default());
    let compositor = std::thread::spawn(move || server::run(receive, updates).unwrap());
    send.send(Command::Client(host, Default::default()))
        .unwrap();
    let mut client = Client(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "wayland::tests::gtk_client"])
            .env("AGENTAPS_TEST_WINDOW", "1")
            .env("WAYLAND_SOCKET", "0")
            .env("XDG_RUNTIME_DIR", runtime.path())
            .env("GDK_BACKEND", "wayland")
            .env("GSK_RENDERER", "cairo")
            .env("GTK_A11Y", "none")
            .stdin(Stdio::from(OwnedFd::from(guest)))
            .spawn()
            .unwrap(),
    );
    until(&mut rx, |view| {
        view.windows
            .iter()
            .any(|(id, title)| *id == 1 && title == "Input")
    });
    send.send(Command::Visible(true)).unwrap();
    send.send(Command::Resize(Viewport {
        width: 440,
        height: 240,
        scale: 1.25,
    }))
    .unwrap();
    until(&mut rx, |view| {
        view.frame.as_ref().is_some_and(|frame| {
            frame.size(0) == gpui_kit::size(550.into(), 300.into())
                && frame.as_bytes(0).unwrap().chunks_exact(4).any(|p| p[0] > 0)
        })
    });
    send.send(Command::Focus(true)).unwrap();
    for down in [true, false] {
        send.send(Command::Key(
            1,
            Key {
                key: "x".into(),
                text: Some("x".into()),
                down,
                modifiers: Modifiers::default(),
            },
        ))
        .unwrap();
    }
    until(&mut rx, |view| {
        view.windows.iter().any(|(_, title)| title == "x")
    });
    for _ in 0..2 {
        for (down, name, text) in [(true, "eacute", Some("é")), (false, "e", None)] {
            send.send(Command::Key(
                1,
                Key {
                    key: name.into(),
                    text: text.map(str::to_owned),
                    modifiers: Modifiers::default(),
                    down,
                },
            ))
            .unwrap();
        }
    }
    until(&mut rx, |view| {
        view.windows.iter().any(|(_, title)| title == "xéé")
    });
    let shortcut = |name: &str| {
        for down in [true, false] {
            send.send(Command::Key(
                1,
                Key {
                    key: name.into(),
                    text: None,
                    down,
                    modifiers: Modifiers {
                        control: true,
                        ..Default::default()
                    },
                },
            ))
            .unwrap();
        }
    };
    let (paste, requests) = async_channel::bounded(2);
    send.send(Command::Clipboard(paste)).unwrap();
    shortcut("v");
    let fd = smol::block_on(smol::future::race(
        async { requests.recv().await.unwrap() },
        async {
            smol::Timer::after(Duration::from_secs(5)).await;
            panic!("Missing paste request")
        },
    ));
    use std::io::Write;
    std::fs::File::from(fd)
        .write_all("clipboard".as_bytes())
        .unwrap();
    until(&mut rx, |v| {
        v.windows.iter().any(|(_, title)| title == "xééclipboard")
    });
    shortcut("a");
    shortcut("c");
    until(&mut rx, |v| v.copied.as_deref() == Some("xééclipboard"));
    send.send(Command::Close(1)).unwrap();
    until(&mut rx, |view| view.windows.is_empty());
    assert!(client.0.wait().unwrap().success());
    drop(send);
    drop(rx);
    compositor.join().unwrap();
}

mod protocol {
    use super::*;
    use std::os::fd::AsFd;
    use wayland_client::{
        Connection, Dispatch, QueueHandle, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface},
    };
    use wayland_protocols::xdg::shell::client::{
        xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
    };

    #[derive(Default)]
    struct ClientState {
        configures: usize,
        popup: Option<(i32, i32, i32, i32)>,
    }

    delegate_noop!(ClientState: ignore wl_compositor::WlCompositor);
    delegate_noop!(ClientState: ignore wl_surface::WlSurface);
    delegate_noop!(ClientState: ignore wl_shm::WlShm);
    delegate_noop!(ClientState: ignore wl_shm_pool::WlShmPool);
    delegate_noop!(ClientState: ignore wl_buffer::WlBuffer);
    delegate_noop!(ClientState: ignore xdg_toplevel::XdgToplevel);
    delegate_noop!(ClientState: ignore xdg_positioner::XdgPositioner);
    delegate_noop!(ClientState: ignore xdg_wm_base::XdgWmBase);

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ClientState {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<xdg_surface::XdgSurface, ()> for ClientState {
        fn event(
            state: &mut Self,
            surface: &xdg_surface::XdgSurface,
            event: xdg_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                state.configures += 1;
                surface.ack_configure(serial);
            }
        }
    }
    impl Dispatch<xdg_popup::XdgPopup, ()> for ClientState {
        fn event(
            state: &mut Self,
            _: &xdg_popup::XdgPopup,
            event: xdg_popup::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } = event
            {
                state.popup = Some((x, y, width, height));
            }
        }
    }

    #[test]
    fn a_toplevel_remaps_and_its_popup_fits_the_viewport() {
        let (host, guest) = UnixStream::pair().unwrap();
        let (send, recv) = channel::channel();
        let (updates, mut rx) = watch::channel(Presentation::default());
        let worker = std::thread::spawn(move || server::run(recv, updates).unwrap());
        send.send(Command::Client(host, Default::default()))
            .unwrap();
        let conn = Connection::from_socket(guest).unwrap();
        let (globals, mut queue) = registry_queue_init::<ClientState>(&conn).unwrap();
        let q = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(&q, 1..=4, ()).unwrap();
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&q, 3..=3, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(&q, 1..=1, ()).unwrap();
        let surface = compositor.create_surface(&q, ());
        let role = shell.get_xdg_surface(&surface, &q, ());
        let top = role.get_toplevel(&q, ());
        let mut state = ClientState::default();
        queue.roundtrip(&mut state).unwrap();
        assert_eq!(state.configures, 0);
        assert!(rx.borrow().windows.is_empty());
        let file = tempfile::tempfile().unwrap();
        file.set_len(640 * 480 * 4).unwrap();
        let pool = shm.create_pool(file.as_fd(), 640 * 480 * 4, &q, ());
        let buffer = pool.create_buffer(0, 640, 480, 640 * 4, wl_shm::Format::Argb8888, &q, ());
        for title in ["First mapping", "Reopened"] {
            let previous = state.configures;
            top.set_title(title.into());
            surface.commit();
            queue.roundtrip(&mut state).unwrap();
            assert_eq!(state.configures, previous + 1);
            assert!(rx.borrow().windows.is_empty());
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
            queue.roundtrip(&mut state).unwrap();
            assert_eq!(rx.borrow().windows.len(), 1);
            assert_eq!(rx.borrow().windows[0].1, title);
            if title == "First mapping" {
                surface.attach(None, 0, 0);
                surface.commit();
                queue.roundtrip(&mut state).unwrap();
                assert!(rx.borrow().windows.is_empty());
            }
        }
        let editor = rx.borrow().active();
        for is_dialog in [false, true] {
            let other = compositor.create_surface(&q, ());
            let other_role = shell.get_xdg_surface(&other, &q, ());
            let other_top = other_role.get_toplevel(&q, ());
            other_top.set_title("Second window".into());
            if is_dialog {
                other_top.set_parent(Some(&top));
            }
            other.commit();
            queue.roundtrip(&mut state).unwrap();
            other.attach(Some(&buffer), 0, 0);
            other.commit();
            queue.roundtrip(&mut state).unwrap();
            assert_eq!(rx.borrow().windows.len(), 2);
            assert_eq!(rx.borrow().active() == editor, !is_dialog);
            other_top.destroy();
            other_role.destroy();
            other.destroy();
            queue.roundtrip(&mut state).unwrap();
            assert_eq!(rx.borrow().active(), editor);
        }
        let menu = compositor.create_surface(&q, ());
        let menu_role = shell.get_xdg_surface(&menu, &q, ());
        let pos = shell.create_positioner(&q, ());
        pos.set_size(140, 80);
        pos.set_reactive();
        pos.set_anchor_rect(625, 470, 1, 1);
        pos.set_anchor(xdg_positioner::Anchor::BottomRight);
        pos.set_gravity(xdg_positioner::Gravity::BottomRight);
        pos.set_constraint_adjustment(
            xdg_positioner::ConstraintAdjustment::SlideX
                | xdg_positioner::ConstraintAdjustment::SlideY,
        );
        let popup = menu_role.get_popup(Some(&role), &pos, &q, ());
        menu.commit();
        queue.roundtrip(&mut state).unwrap();
        assert_eq!(state.popup, Some((500, 400, 140, 80)));
        let menu_buffer = pool.create_buffer(0, 140, 80, 140 * 4, wl_shm::Format::Argb8888, &q, ());
        menu.attach(Some(&menu_buffer), 0, 0);
        menu.commit();
        queue.roundtrip(&mut state).unwrap();
        send.send(Command::Resize(Viewport {
            width: 600,
            height: 440,
            scale: 1.,
        }))
        .unwrap();
        send.send(Command::Visible(true)).unwrap();
        until(&mut rx, |v| {
            v.frame
                .as_ref()
                .is_some_and(|f| f.size(0) == gpui_kit::size(600.into(), 440.into()))
        });
        queue.roundtrip(&mut state).unwrap();
        assert_eq!(state.popup, Some((460, 360, 140, 80)));
        pos.set_anchor_rect(0, 0, 1, 1);
        popup.reposition(&pos, 1);
        queue.roundtrip(&mut state).unwrap();
        assert_eq!(state.popup, Some((1, 1, 140, 80)));
        drop(send);
        worker.join().unwrap();
    }
}
