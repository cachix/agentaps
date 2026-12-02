use anyhow::{Context, Result, bail};
use smithay::reexports::wayland_server::ListeningSocket;
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, IsTerminal, Read, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) const ENDPOINT: &str = "AGENTAPS_APP_SOCKET";
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Mapping {
    reply: Mutex<Option<UnixStream>>,
    source: super::Launcher,
}

impl Mapping {
    pub(super) fn mapped(
        &self,
        id: u64,
        updates: &tokio::sync::watch::Sender<super::Presentation>,
    ) {
        if let Some(mut reply) = self.reply.lock().unwrap().take()
            && writeln!(reply, "{id}").is_ok()
        {
            updates.send_modify(|view| view.launched = Some((id, self.source)));
        }
    }
}

pub(super) struct Launch {
    pub socket: ListeningSocket,
    pub mapping: Arc<Mapping>,
    started: Instant,
}

impl Launch {
    pub fn accept(mut reply: UnixStream, prefix: &str, source: super::Launcher) -> Result<Self> {
        let socket = ListeningSocket::bind(prefix)?;
        writeln!(reply, "{}", socket.socket_name().unwrap().to_string_lossy())?;
        reply.set_nonblocking(true)?;
        Ok(Self {
            socket,
            mapping: Arc::new(Mapping {
                reply: Mutex::new(Some(reply)),
                source,
            }),
            started: Instant::now(),
        })
    }

    pub fn pending(&self) -> bool {
        if self.started.elapsed() >= TIMEOUT {
            return false;
        }
        let reply = self.mapping.reply.lock().unwrap();
        let Some(mut stream) = reply.as_ref() else {
            return false;
        };
        matches!(stream.read(&mut [0]), Err(err) if err.kind() == std::io::ErrorKind::WouldBlock)
    }

    pub fn live(&self) -> bool {
        Arc::strong_count(&self.mapping) > 1 || self.pending()
    }
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    match launch(args) {
        Ok(id) => {
            println!("Opened window {id}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err:#}");
            ExitCode::FAILURE
        }
    }
}

fn launch(mut args: impl Iterator<Item = OsString>) -> Result<u64> {
    let program = args
        .next()
        .context("Usage: agentaps app PROGRAM [ARGUMENT ...]")?;
    let address = std::env::var_os(ENDPOINT)
        .context("Open a local Wayland session in Agentaps to use this command")?;
    let address = PathBuf::from(address);
    let stream = UnixStream::connect(&address).context("Session closed")?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    let mut stream = BufReader::new(stream);
    let mut display = String::new();
    if stream.read_line(&mut display)? == 0 {
        bail!("The session closed before launch");
    }
    let stderr = if std::io::stderr().is_terminal() {
        Stdio::inherit()
    } else {
        Stdio::null()
    };
    let mut child = Command::new(&program)
        .args(args)
        .env(
            "WAYLAND_DISPLAY",
            address.with_file_name(display.trim_end()),
        )
        .env_remove("WAYLAND_SOCKET")
        .env("GDK_BACKEND", "wayland")
        .env("QT_QPA_PLATFORM", "wayland")
        .env("SDL_VIDEODRIVER", "wayland")
        .env("MOZ_ENABLE_WAYLAND", "1")
        .env("ELECTRON_OZONE_PLATFORM_HINT", "wayland")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .process_group(0)
        .spawn()
        .with_context(|| format!("Could not start {}", program.to_string_lossy()))?;
    stream
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(100)))?;
    let started = Instant::now();
    let mut reply = String::new();
    loop {
        match stream.read_line(&mut reply) {
            Ok(0) => bail!(
                "No window opened on the session display. Run the program directly to use the desktop."
            ),
            Ok(_) => {
                return reply
                    .trim()
                    .parse()
                    .context("Invalid window identifier from Agentaps");
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) => {}
            Err(err) => return Err(err.into()),
        }
        if let Some(status) = child.try_wait()?
            && !status.success()
        {
            bail!(
                "{} exited ({status}) without opening a session window. Run it directly to use the desktop.",
                program.to_string_lossy()
            );
        }
        if started.elapsed() >= TIMEOUT {
            bail!(
                "No session window appeared within 15 seconds. Check the desktop for an existing instance."
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::{Launcher, Presentation};

    #[test]
    fn a_window_mapped_after_the_launcher_disconnects_keeps_the_current_selection() {
        let (client, server) = UnixStream::pair().unwrap();
        let mapping = Mapping {
            reply: Mutex::new(Some(server)),
            source: Launcher::Picker,
        };
        let (updates, state) = tokio::sync::watch::channel(Presentation::default());
        drop(client);
        mapping.mapped(15, &updates);
        assert!(state.borrow().launched.is_none());
    }

    #[test]
    fn mapping_acknowledges_only_its_launcher_and_only_once() {
        let (first, mut first_reply) = UnixStream::pair().unwrap();
        let (second, mut second_reply) = UnixStream::pair().unwrap();
        first_reply.set_nonblocking(true).unwrap();
        let first = Mapping {
            reply: Mutex::new(Some(first)),
            source: Launcher::Terminal,
        };
        let second = Mapping {
            reply: Mutex::new(Some(second)),
            source: Launcher::Agent,
        };
        let (view, rx) = tokio::sync::watch::channel(Presentation::default());
        second.mapped(12, &view);
        assert_eq!(rx.borrow().launched, Some((12, Launcher::Agent)));
        assert_eq!(
            first_reply.read(&mut [0]).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        first.mapped(13, &view);
        second.mapped(14, &view);
        assert_eq!(rx.borrow().launched, Some((13, Launcher::Terminal)));
        let mut text = String::new();
        first_reply.set_nonblocking(false).unwrap();
        first_reply.read_to_string(&mut text).unwrap();
        assert_eq!(text, "13\n");
        text.clear();
        second_reply.read_to_string(&mut text).unwrap();
        assert_eq!(text, "12\n");
    }
}
