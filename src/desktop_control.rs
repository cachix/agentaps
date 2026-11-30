use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowCommand {
    Show,
    Toggle,
}

impl WindowCommand {
    fn as_str(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Toggle => "toggle",
        }
    }
}

pub(crate) struct Request {
    pub(crate) command: WindowCommand,
    pub(crate) reply: mpsc::Sender<Result<(), String>>,
}

pub(crate) struct DesktopControl {
    path: PathBuf,
    address: SocketAddr,
    requests: async_channel::Receiver<Request>,
    _lock: File,
}

fn endpoint_path() -> Result<PathBuf, String> {
    Ok(crate::config::path()?.with_file_name("desktop-control"))
}

fn lock_file(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path.with_extension("lock"))
}

impl DesktopControl {
    /// Returns None when another process already owns the desktop for this profile.
    pub(crate) fn start() -> Result<Option<Self>, String> {
        Self::start_at(&endpoint_path()?).map_err(|error| error.to_string())
    }

    fn start_at(path: &Path) -> io::Result<Option<Self>> {
        let directory = path.parent().unwrap();
        fs::create_dir_all(directory)?;
        let lock = lock_file(path, true)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let auth = hex::encode(iroh::SecretKey::generate().to_bytes());
        let mut endpoint = tempfile::NamedTempFile::new_in(directory)?;
        writeln!(endpoint, "{address} {auth}")?;
        endpoint.persist(path)?;

        let (send, requests) = async_channel::bounded(1);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if send.is_closed() {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let _ = serve(&mut stream, &auth, &send);
            }
        });
        Ok(Some(Self {
            path: path.to_owned(),
            address,
            requests,
            _lock: lock,
        }))
    }

    pub(crate) fn requests(&self) -> async_channel::Receiver<Request> {
        self.requests.clone()
    }
}

impl Drop for DesktopControl {
    fn drop(&mut self) {
        self.requests.close();
        // Wake the listener and remove discovery while still holding the profile lock.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
        let _ = fs::remove_file(&self.path);
    }
}

fn serve(
    stream: &mut TcpStream,
    auth: &str,
    send: &async_channel::Sender<Request>,
) -> io::Result<()> {
    use subtle::ConstantTimeEq;

    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    BufReader::new(&mut *stream)
        .take(256)
        .read_line(&mut line)?;
    let Some((credential, command)) = line.trim_end().split_once(' ') else {
        return writeln!(stream, "Invalid desktop control request");
    };
    if !bool::from(credential.as_bytes().ct_eq(auth.as_bytes())) {
        return writeln!(stream, "Invalid desktop control request");
    }
    let command = match command {
        "show" => WindowCommand::Show,
        "toggle" => WindowCommand::Toggle,
        _ => return writeln!(stream, "Invalid desktop control request"),
    };
    let (reply, result) = mpsc::channel();
    if send.try_send(Request { command, reply }).is_err() {
        return writeln!(stream, "Agentaps desktop is unavailable");
    }
    match result.recv_timeout(TIMEOUT) {
        Ok(Ok(())) => writeln!(stream, "ok"),
        Ok(Err(error)) => writeln!(stream, "{error}"),
        Err(_) => writeln!(stream, "Agentaps desktop did not respond"),
    }
}

pub(crate) fn request(command: WindowCommand) -> Result<(), String> {
    request_at(&endpoint_path()?, command)
}

fn request_at(path: &Path, command: WindowCommand) -> Result<(), String> {
    let lock = lock_file(path, false).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            "Agentaps desktop is not running".to_owned()
        } else {
            error.to_string()
        }
    })?;
    match lock.try_lock() {
        Ok(()) => return Err("Agentaps desktop is not running".into()),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(error)) => return Err(error.to_string()),
    }
    let started = Instant::now();
    // A concurrent launch can acquire the lock just before publishing its address.
    let (mut stream, auth) = loop {
        match connect(path) {
            Ok(connection) => break connection,
            Err(error) if started.elapsed() >= Duration::from_secs(2) => {
                return Err(error.to_string());
            }
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    let exchange = || -> io::Result<String> {
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        writeln!(stream, "{auth} {}", command.as_str())?;
        let mut response = String::new();
        BufReader::new(stream).take(512).read_line(&mut response)?;
        Ok(response.trim().to_owned())
    };
    match exchange().map_err(|error| error.to_string())?.as_str() {
        "ok" => Ok(()),
        "" => Err("Agentaps desktop closed the connection".into()),
        error => Err(error.into()),
    }
}

fn connect(path: &Path) -> io::Result<(TcpStream, String)> {
    let mut endpoint = String::new();
    File::open(path)?.take(256).read_to_string(&mut endpoint)?;
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid desktop control endpoint",
        )
    };
    let (address, auth) = endpoint.trim_end().split_once(' ').ok_or_else(invalid)?;
    let address: SocketAddr = address.parse().map_err(|_| invalid())?;
    if !address.ip().is_loopback()
        || auth.len() != 64
        || !auth.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(invalid());
    }
    let stream = TcpStream::connect_timeout(&address, Duration::from_millis(100))?;
    Ok((stream, auth.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_commands_reach_the_running_instance_and_wait_for_a_reply() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("desktop-control");
        assert!(request_at(&path, WindowCommand::Toggle).is_err());
        let server = DesktopControl::start_at(&path).unwrap().unwrap();
        assert!(DesktopControl::start_at(&path).unwrap().is_none());

        for command in [WindowCommand::Toggle, WindowCommand::Show] {
            std::thread::scope(|scope| {
                let result = scope.spawn(|| {
                    let result = request_at(&path, command);
                    if result.is_err() {
                        server.requests.close();
                    }
                    result
                });
                let request = server.requests.recv_blocking().unwrap();
                assert_eq!(request.command, command);
                assert!(!result.is_finished());
                request.reply.send(Ok(())).unwrap();
                result.join().unwrap().unwrap();
            });
        }

        drop(server);
        assert!(request_at(&path, WindowCommand::Toggle).is_err());
        assert!(DesktopControl::start_at(&path).unwrap().is_some());
    }

    #[test]
    fn desktop_control_rejects_unauthenticated_requests() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("desktop-control");
        let server = DesktopControl::start_at(&path).unwrap().unwrap();
        let mut stream = TcpStream::connect(server.address).unwrap();
        writeln!(stream, "invalid toggle").unwrap();
        let mut response = String::new();
        BufReader::new(stream).read_line(&mut response).unwrap();
        assert_eq!(response.trim(), "Invalid desktop control request");
        assert!(server.requests.is_empty());
    }
}
