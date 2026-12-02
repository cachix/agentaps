mod keys;
pub(crate) mod launch;
mod panel;
mod server;

pub(crate) use panel::WindowPanel;

use gpui_kit::{App, AppContext, Entity, Modifiers, Window};
use smithay::reexports::{calloop::channel, wayland_server::ListeningSocket};
use std::{os::unix::net::UnixStream, sync::Arc};
use tokio::sync::watch;

#[derive(Clone, Copy, PartialEq)]
struct Viewport {
    width: i32,
    height: i32,
    scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 640,
            height: 480,
            scale: 1.,
        }
    }
}

impl Viewport {
    fn fit(self, width: i32, height: i32) -> f64 {
        (f64::from(self.width) / f64::from(width.max(1)))
            .min(f64::from(self.height) / f64::from(height.max(1)))
            .min(1.)
    }

    fn pixels(self) -> (i32, i32) {
        (
            (self.width as f32 * self.scale).round().max(1.) as i32,
            (self.height as f32 * self.scale).round().max(1.) as i32,
        )
    }
}

struct Key {
    key: String,
    text: Option<String>,
    modifiers: Modifiers,
    down: bool,
}

enum PointerAction {
    Move,
    Button(u32, bool),
    Scroll(f64, f64),
}
struct Pointer {
    x: f64,
    y: f64,
    action: PointerAction,
}

enum Command {
    Client(UnixStream, Arc<launch::Mapping>),
    Resize(Viewport),
    Visible(bool),
    Select(u64),
    Close(u64),
    Clipboard(async_channel::Sender<std::os::fd::OwnedFd>),
    Focus(bool),
    Modifiers(Modifiers),
    Key(u64, Key),
    Pointer(u64, Pointer),
}

#[derive(Clone, Default)]
struct Presentation {
    windows: Arc<[(u64, String)]>,
    launched: Option<(u64, Launcher)>,
    copy_version: u64,
    copied: Option<Arc<str>>,
    frame: Option<Arc<gpui_kit::RenderImage>>,
}

impl Presentation {
    fn active(&self) -> Option<u64> {
        self.windows.last().map(|(id, _)| *id)
    }

    fn set_windows(&mut self, windows: Arc<[(u64, String)]>) {
        if self.active() != windows.last().map(|(id, _)| *id) {
            self.frame = None;
        }
        self.windows = windows;
    }

    fn set_frame(&mut self, pixels: image::RgbaImage) {
        self.frame = Some(Arc::new(gpui_kit::RenderImage::new([image::Frame::new(
            pixels,
        )])));
    }
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Hash)]
pub(crate) enum Launcher {
    #[default]
    Agent,
    Terminal,
    #[cfg(any(feature = "rio-terminal", test))]
    Picker,
}

#[derive(Default)]
pub(crate) struct SessionDisplay {
    sockets: std::collections::HashMap<Launcher, ListeningSocket>,
    pub last_launch: Option<u64>,
    launches: Vec<launch::Launch>,
    next_launch: u64,
    pub attached: bool,
    pub showing: bool,
    pub return_to_shell: bool,
    pub panel: Option<Entity<WindowPanel>>,
}

impl SessionDisplay {
    #[cfg(test)]
    pub(crate) fn with_test_window(window: &mut Window, cx: &mut App) -> Self {
        let (send, _) = channel::channel();
        let (_updates, rx) = watch::channel(Presentation {
            windows: [(1, "Unsaved changes".into())].into(),
            ..Default::default()
        });
        Self {
            panel: Some(cx.new(|cx| WindowPanel::new(send, rx, window, cx))),
            ..Default::default()
        }
    }

    pub fn launch_pending(&self) -> bool {
        self.launches.iter().any(launch::Launch::pending)
    }

    pub fn environment(
        &mut self,
        session: u64,
        source: Launcher,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let socket = match self.sockets.entry(source) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let name = format!("agentaps-{}-{session}-{source:?}", std::process::id());
                e.insert(ListeningSocket::bind(name)?)
            }
        };
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .ok_or_else(|| anyhow::anyhow!("XDG_RUNTIME_DIR is missing"))?;
        let address = std::path::PathBuf::from(runtime).join(socket.socket_name().unwrap());
        Ok(vec![(
            launch::ENDPOINT.into(),
            address.to_string_lossy().into_owned(),
        )])
    }

    pub fn poll(&mut self, window: &mut Window, cx: &mut App) -> anyhow::Result<()> {
        for (source, socket) in &self.sockets {
            let prefix = socket.socket_name().unwrap().to_string_lossy();
            while let Some(stream) = socket.accept()? {
                self.next_launch += 1;
                self.launches.push(launch::Launch::accept(
                    stream,
                    &format!("{prefix}-{}", self.next_launch),
                    *source,
                )?);
            }
        }
        for launch in &self.launches {
            while let Some(stream) = launch.socket.accept()? {
                if self.panel.is_none() {
                    let (send, recv) = channel::channel();
                    let (updates, rx) = watch::channel(Presentation::default());
                    std::thread::Builder::new()
                        .name("session-wayland".into())
                        .spawn(move || {
                            if let Err(err) = server::run(recv, updates) {
                                eprintln!("Session Wayland display stopped: {err}");
                            }
                        })?;
                    self.panel = Some(cx.new(|cx| WindowPanel::new(send, rx, window, cx)));
                }
                let panel = self.panel.as_ref().unwrap().read(cx);
                if panel
                    .commands
                    .send(Command::Client(stream, launch.mapping.clone()))
                    .is_err()
                {
                    self.panel = None;
                    anyhow::bail!("Session display disconnected");
                }
            }
        }
        self.launches.retain(launch::Launch::live);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
