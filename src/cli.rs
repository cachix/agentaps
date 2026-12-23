use crate::acp::Event;
use serde_json::Value;
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Command, ExitCode},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    time::Duration,
};

const ADDRESS_ENV: &str = "AGENTAPS_CONTROL_ADDR";
// Agent shell tools commonly strip environment names containing TOKEN or SECRET.
const TOKEN_ENV: &str = "AGENTAPS_CONTROL_AUTH";
const TIMEOUT: Duration = Duration::from_secs(10);
const SESSION_SKILL: &str = include_str!("../skills/agentaps/SKILL.md");
const SESSION_SKILL_URI: &str = "agentaps://skills/agentaps/SKILL.md";
const NEW_SESSION_HELP: &str = "Usage: agentaps new-session [--no-open] [--json]\n\n  --no-open  Create the session without opening a desktop pane\n  --json     Print the Agentaps session ID as JSON\n  -h, --help Show this help";

const MAX_REQUEST_BYTES: u64 = 256 * 1024;
const THREAD_HELP: &str = "Usage: agentaps thread <command> [--json]\n\n  start --title <title> <task>  Start a session that works on the task\n  list                          List the threads this session started\n  read <id> [<first> [<last>]]  Print a thread's state and last reply, or a range of its turns\n  send <id> <message>           Give a thread more work\n\nUse - as the task or message to read it from standard input.\nA turn is one message to the thread and its reply. 1 is the first turn and -1 the last,\nso `read 12 -3` prints the last three and `read 12 1 -1` all of them.\n\n  --json     Print the result as JSON\n  -h, --help Show this help";

/// What a session can ask about the threads it started.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum ThreadRequest {
    Start { title: String, task: String },
    List,
    Read { id: u64, turns: Option<(i64, i64)> },
    Send { id: u64, message: String },
}

pub fn run_toggle(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    const HELP: &str =
        "Usage: agentaps toggle\n\nShow or hide the running Agentaps desktop window.";
    if let Some(arg) = args.next() {
        if matches!(arg.to_str(), Some("-h" | "--help")) && args.next().is_none() {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        eprintln!("{HELP}");
        return ExitCode::from(2);
    }
    match crate::desktop_control::request(crate::desktop_control::WindowCommand::Toggle) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Could not toggle Agentaps: {error}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn skill_system_prompt() -> serde_json::Value {
    serde_json::json!({"mode":"append","content":[{"type":"text","text":SESSION_SKILL}]})
}

pub(crate) fn is_skill_context(block: &serde_json::Value) -> bool {
    (block["type"] == "resource" && block["resource"]["uri"] == SESSION_SKILL_URI)
        || (block["type"] == "text" && block["text"].as_str().is_some_and(is_skill_text))
}

/// Every version of the skill starts like this, also those in older conversations.
/// Windows builds can embed it with CRLF line endings, which `lines` accepts.
fn is_skill_text(text: &str) -> bool {
    let mut lines = text.lines();
    lines.next() == Some("---")
        && lines.next() == Some("name: agentaps")
        && lines
            .next()
            .is_some_and(|line| line.starts_with("description: "))
}

/// Older adapters can replay the injected resource as a URI and context in text chunks.
pub(crate) fn remove_replayed_skill_context(text: &mut String) -> bool {
    let opening = "<context ref=\"agentaps://skills/agentaps/SKILL.md\">";
    let closing = "</context>";
    let mut removed = false;
    while let Some((before, body)) = text.split_once(opening) {
        let Some(end) = body.find(closing) else {
            break;
        };
        let start = before
            .trim_end_matches(['\r', '\n'])
            .strip_suffix(SESSION_SKILL_URI)
            .map_or(before.len(), str::len);
        let end = before.len() + opening.len() + end + closing.len();
        text.replace_range(start..end, "");
        removed = true;
    }
    removed
}

pub fn run_new_session(args: impl Iterator<Item = OsString>) -> ExitCode {
    let mut open = true;
    let mut json = false;
    for arg in args {
        match arg.to_str() {
            Some("--no-open") => open = false,
            Some("--json") => json = true,
            Some("-h" | "--help") => {
                println!("{NEW_SESSION_HELP}");
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!(
                    "Unrecognized option {}\n{NEW_SESSION_HELP}",
                    arg.to_string_lossy()
                );
                return ExitCode::from(2);
            }
        }
    }
    match new_session(open) {
        Ok(id) => {
            if json {
                println!("{}", serde_json::json!({"session_id": id}));
            } else if open {
                println!("Opened session {id}");
            } else {
                println!("Created session {id}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn new_session(open: bool) -> Result<u64, String> {
    let (address, token) = control_environment("new-session")?;
    request(&address, &token, open).map_err(|error| format!("Could not create a session: {error}"))
}

/// Parses the arguments after `agentaps thread`. The flag asks for JSON output.
fn parse_thread_args(
    args: impl Iterator<Item = OsString>,
    stdin: impl FnOnce() -> std::io::Result<String>,
) -> Result<(ThreadRequest, bool), String> {
    let mut json = false;
    let mut title = None;
    let mut options = true;
    let mut values = Vec::new();
    let mut args = args.map(|arg| {
        arg.into_string()
            .map_err(|arg| format!("Not valid text: {}", arg.to_string_lossy()))
    });
    while let Some(arg) = args.next().transpose()? {
        match arg.as_str() {
            "--" if options => options = false,
            "--json" if options => json = true,
            "--title" if options => {
                title = Some(args.next().transpose()?.ok_or("--title needs a value")?);
            }
            option
                if options
                    && option.len() > 1
                    && option.starts_with('-')
                    && option.parse::<i64>().is_err() =>
            {
                return Err(format!("Unrecognized option {option}"));
            }
            _ => values.push(arg),
        }
    }
    let id = |value: &str| {
        value
            .parse::<u64>()
            .map_err(|_| format!("Not a thread ID: {value}"))
    };
    let turn = |value: &str| match value.parse::<i64>() {
        Ok(turn) if turn != 0 => Ok(turn),
        _ => Err(format!("Not a turn: {value}")),
    };
    let text = |value: &str| match value {
        "-" => stdin().map_err(|error| format!("Could not read standard input: {error}")),
        value => Ok(value.to_owned()),
    };
    let values: Vec<_> = values.iter().map(String::as_str).collect();
    if title.is_some() && values.first() != Some(&"start") {
        return Err("--title only works with start".into());
    }
    let request = match values.as_slice() {
        ["start", task] => ThreadRequest::Start {
            title: title.ok_or("Give the thread a title with --title")?,
            task: text(task)?,
        },
        ["list"] => ThreadRequest::List,
        ["read", thread] => ThreadRequest::Read {
            id: id(thread)?,
            turns: None,
        },
        ["read", thread, first] => ThreadRequest::Read {
            id: id(thread)?,
            turns: Some((turn(first)?, -1)),
        },
        ["read", thread, first, last] => ThreadRequest::Read {
            id: id(thread)?,
            turns: Some((turn(first)?, turn(last)?)),
        },
        ["send", thread, message] => ThreadRequest::Send {
            id: id(thread)?,
            message: text(message)?,
        },
        _ => return Err("Unrecognized arguments. Quote a task or message of several words".into()),
    };
    Ok((request, json))
}

fn describe_thread_result(request: &ThreadRequest, result: &Value) -> String {
    let line = |thread: &Value| {
        format!(
            "{} {} {}",
            thread["id"],
            thread["state"].as_str().unwrap_or_default(),
            thread["title"].as_str().unwrap_or_default()
        )
    };
    match request {
        ThreadRequest::Start { .. } => format!("Started thread {}", result["id"]),
        ThreadRequest::Send { id, .. } => format!("Sent to thread {id}"),
        ThreadRequest::List => match result.as_array() {
            Some(threads) if !threads.is_empty() => {
                threads.iter().map(line).collect::<Vec<_>>().join("\n")
            }
            _ => "No threads".into(),
        },
        ThreadRequest::Read { .. } => {
            let reply =
                |value: &Value| value["reply"].as_str().unwrap_or("No reply yet").to_owned();
            let text = match result["conversation"].as_array() {
                Some(turns) => turns
                    .iter()
                    .map(|turn| {
                        format!(
                            "[Turn {}, message]\n{}\n\n[Turn {}, reply]\n{}",
                            turn["turn"],
                            turn["message"].as_str().unwrap_or_default(),
                            turn["turn"],
                            reply(turn)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                None => reply(result),
            };
            format!("{}, turns: {}\n\n{text}", line(result), result["turns"])
        }
    }
}

pub fn run_thread(args: impl Iterator<Item = OsString>) -> ExitCode {
    let args: Vec<_> = args.collect();
    if matches!(args.as_slice(), [arg] if arg == "-h" || arg == "--help") {
        println!("{THREAD_HELP}");
        return ExitCode::SUCCESS;
    }
    let (request, json) = match parse_thread_args(args.into_iter(), || {
        std::io::read_to_string(std::io::stdin())
    }) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{error}\n{THREAD_HELP}");
            return ExitCode::from(2);
        }
    };
    let result = control_environment("thread")
        .and_then(|(address, token)| request_thread(&address, &token, &request));
    match result {
        Ok(result) if json => println!("{result}"),
        Ok(result) => println!("{}", describe_thread_result(&request, &result)),
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn control_environment(command: &str) -> Result<(String, String), String> {
    let address = std::env::var(ADDRESS_ENV)
        .map_err(|_| format!("Run agentaps {command} from a local Agentaps agent session"))?;
    let token = std::env::var(TOKEN_ENV)
        .map_err(|_| "Agentaps session control token is missing".to_owned())?;
    Ok((address, token))
}

fn request_thread(address: &str, token: &str, request: &ThreadRequest) -> Result<Value, String> {
    let line = format!("{token} thread {}", serde_json::json!(request));
    if line.len() as u64 >= MAX_REQUEST_BYTES {
        return Err("The text is too long. Put it in a file and refer to it".into());
    }
    let response = exchange(address, &line, u64::MAX)?;
    match serde_json::from_str::<Result<Value, String>>(&response) {
        Ok(result) => result,
        Err(_) if response.is_empty() => Err("Session control connection closed".into()),
        Err(_) => Err(response),
    }
}

/// Sends one line to the control endpoint and returns the line it answers with.
fn exchange(address: &str, line: &str, response_limit: u64) -> Result<String, String> {
    let address: SocketAddr = address.parse().map_err(|_| "Invalid control address")?;
    if !address.ip().is_loopback() {
        return Err("Control address must be on localhost".into());
    }
    let exchange = || -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        writeln!(stream, "{line}")?;
        let mut response = String::new();
        BufReader::new(stream)
            .take(response_limit)
            .read_line(&mut response)?;
        Ok(response.trim().to_owned())
    };
    exchange().map_err(|error| error.to_string())
}

fn request(address: &str, token: &str, open: bool) -> Result<u64, String> {
    let command = if open {
        "new-session"
    } else {
        "new-session --no-open"
    };
    let response = exchange(address, &format!("{token} {command}"), 512)?;
    let prefix = if open { "ok Opened session " } else { "ok " };
    if let Some(id) = response.strip_prefix(prefix) {
        return id
            .parse()
            .map_err(|_| "Invalid session ID in response".into());
    }
    Err(if response.is_empty() {
        "Session control connection closed".into()
    } else {
        response
    })
}

/// A control endpoint whose lifetime and credentials belong to one agent connection.
pub struct Server {
    address: SocketAddr,
    token: String,
    stopped: Arc<AtomicBool>,
}

impl Server {
    pub fn start(
        agent_id: u64,
        connection_id: u64,
        events: Sender<Event>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let token = hex::encode(iroh::SecretKey::generate().to_bytes());
        let open_request = format!("{token} new-session\n");
        let create_request = format!("{token} new-session --no-open\n");
        let thread_request = format!("{token} thread ");
        let stopped = Arc::new(AtomicBool::new(false));
        let thread_stopped = stopped.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_stopped.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut handle = || -> std::io::Result<()> {
                    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
                    let mut line = String::new();
                    BufReader::new(&stream)
                        .take(MAX_REQUEST_BYTES)
                        .read_line(&mut line)?;
                    if let Some(request) = line.strip_prefix(&thread_request) {
                        let result = serde_json::from_str(request)
                            .map_err(|error| format!("Invalid thread request: {error}"))
                            .and_then(|request| {
                                let (reply, result) = mpsc::channel();
                                events
                                    .send(Event::Thread {
                                        agent_id,
                                        connection_id,
                                        request,
                                        reply,
                                    })
                                    .map_err(|_| "Agentaps workspace is closed".to_owned())?;
                                result.recv_timeout(TIMEOUT).unwrap_or_else(|_| {
                                    Err("Agentaps session is no longer available".into())
                                })
                            });
                        return writeln!(stream, "{}", serde_json::json!(result));
                    }
                    let open = if line == open_request {
                        true
                    } else if line == create_request {
                        false
                    } else {
                        return writeln!(stream, "Invalid session control request");
                    };
                    let (reply, result) = mpsc::channel();
                    if events
                        .send(Event::NewSession {
                            agent_id,
                            connection_id,
                            open,
                            reply,
                        })
                        .is_err()
                    {
                        return writeln!(stream, "Agentaps workspace is closed");
                    }
                    match result.recv_timeout(TIMEOUT) {
                        // Keep the original wire reply for the foreground command.
                        Ok(Ok(id)) if open => writeln!(stream, "ok Opened session {id}"),
                        Ok(Ok(id)) => writeln!(stream, "ok {id}"),
                        Ok(Err(error)) => writeln!(stream, "{error}"),
                        Err(_) => writeln!(stream, "Agentaps session is no longer available"),
                    }
                };
                let _ = handle();
            }
        });
        Ok(Self {
            address,
            token,
            stopped,
        })
    }

    pub fn configure(&self, process: &mut Command) {
        process
            .env(ADDRESS_ENV, self.address.to_string())
            .env(TOKEN_ENV, &self.token);
        // Make the running binary available even when launched from a build directory.
        if let Ok(executable) = std::env::current_exe()
            && let Some(parent) = executable.parent()
        {
            let mut paths = vec![parent.to_path_buf()];
            if let Some(path) = std::env::var_os("PATH") {
                paths.extend(std::env::split_paths(&path));
            }
            if let Ok(path) = std::env::join_paths(paths) {
                process.env("PATH", path);
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Wake the listener so dropping an agent also releases its listening socket.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_session_reaches_the_calling_connection_and_waits_for_creation() {
        let (events, incoming) = mpsc::channel();
        let server = Server::start(7, 42, events).unwrap();
        for open in [true, false] {
            let address = server.address.to_string();
            let token = server.token.clone();
            let client = std::thread::spawn(move || request(&address, &token, open));
            let event = incoming.recv_timeout(TIMEOUT).unwrap();
            assert_eq!(event.source(), (7, 42));
            let Event::NewSession {
                reply,
                open: requested_open,
                ..
            } = event
            else {
                panic!("Expected new session request")
            };
            assert_eq!(requested_open, open);
            reply.send(Ok(8)).unwrap();
            assert_eq!(client.join().unwrap().unwrap(), 8);
        }
    }

    #[test]
    fn thread_requests_carry_long_text_and_return_results_and_errors() {
        let (events, incoming) = mpsc::channel();
        let server = Server::start(7, 42, events).unwrap();
        let reply_text = "Line one\nLine \"two\"\n".repeat(1000);
        for answer in [
            Ok(serde_json::json!({"id": 8, "reply": reply_text})),
            Err("No such thread".to_owned()),
        ] {
            let request = || ThreadRequest::Start {
                title: "Fix export".into(),
                task: "First line\nSecond line\n".repeat(1000),
            };
            let (address, token) = (server.address.to_string(), server.token.clone());
            let client = std::thread::spawn(move || request_thread(&address, &token, &request()));
            let event = incoming.recv_timeout(TIMEOUT).unwrap();
            assert_eq!(event.source(), (7, 42));
            let Event::Thread {
                request: received,
                reply,
                ..
            } = event
            else {
                panic!("Expected thread request")
            };
            assert_eq!(received, request());
            reply.send(answer.clone()).unwrap();
            assert_eq!(client.join().unwrap(), answer);
        }
        assert!(
            request_thread(&server.address.to_string(), "wrong", &ThreadRequest::List).is_err()
        );
        assert!(incoming.try_recv().is_err());
    }

    #[test]
    fn recognizes_the_skill_of_older_versions() {
        let text = |text: &str| serde_json::json!({"type": "text", "text": text});
        assert!(is_skill_context(&text(SESSION_SKILL)));
        assert!(is_skill_context(&text(
            "---\nname: agentaps\ndescription: Older\n---\n\nOlder instructions"
        )));
        assert!(is_skill_context(&text(
            "---\r\nname: agentaps\r\ndescription: Built on Windows\r\n---\r\n"
        )));
        assert!(!is_skill_context(&text("What does the agentaps skill do?")));
    }

    #[test]
    fn parses_thread_commands() {
        let parse = |args: &[&str]| {
            parse_thread_args(args.iter().map(OsString::from), || Ok("From stdin".into()))
        };
        assert_eq!(
            parse(&["start", "--title", "Fix export", "Do it", "--json"]),
            Ok((
                ThreadRequest::Start {
                    title: "Fix export".into(),
                    task: "Do it".into()
                },
                true
            ))
        );
        assert_eq!(
            parse(&["send", "9", "-"]),
            Ok((
                ThreadRequest::Send {
                    id: 9,
                    message: "From stdin".into()
                },
                false
            ))
        );
        assert_eq!(
            parse(&["send", "9", "--", "--json"]),
            Ok((
                ThreadRequest::Send {
                    id: 9,
                    message: "--json".into()
                },
                false
            ))
        );
        assert_eq!(parse(&["list"]), Ok((ThreadRequest::List, false)));
        assert_eq!(
            parse(&["read", "9"]),
            Ok((ThreadRequest::Read { id: 9, turns: None }, false))
        );
        for (args, turns) in [
            (&["read", "9", "-5"][..], (-5, -1)),
            (&["read", "9", "2", "-1"], (2, -1)),
        ] {
            assert_eq!(
                parse(args),
                Ok((
                    ThreadRequest::Read {
                        id: 9,
                        turns: Some(turns)
                    },
                    false
                ))
            );
        }
        for invalid in [
            &["start", "No title"][..],
            &["start", "--title"],
            &["start", "--title", "Unquoted", "Do", "it"],
            &["list", "--title", "Unused"],
            &["read", "nine"],
            &["read", "9", "0"],
            &["read", "9", "1", "2", "3"],
            &["send", "9"],
            &["--force", "list"],
            &[],
        ] {
            assert!(parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn rejects_invalid_credentials_without_creating_a_session() {
        let (events, incoming) = mpsc::channel();
        let server = Server::start(7, 42, events).unwrap();
        assert!(request(&server.address.to_string(), "wrong", false).is_err());
        assert!(incoming.try_recv().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn control_credentials_reach_agent_shell() {
        let (events, incoming) = mpsc::channel();
        let server = Server::start(7, 42, events).unwrap();
        let mut shell = Command::new("/bin/sh");
        shell.args([
            "-c",
            "printf '%s\\n%s\\n' \"$AGENTAPS_CONTROL_ADDR\" \"$AGENTAPS_CONTROL_AUTH\"",
        ]);
        server.configure(&mut shell);
        let output = shell.output().unwrap();
        assert!(output.status.success());
        let environment = String::from_utf8(output.stdout).unwrap();
        let mut lines = environment.lines();
        let address = lines.next().unwrap().to_owned();
        let token = lines.next().unwrap().to_owned();
        let client = std::thread::spawn(move || request(&address, &token, true));
        let Event::NewSession { reply, .. } = incoming.recv_timeout(TIMEOUT).unwrap() else {
            panic!("Expected new session request")
        };
        reply.send(Ok(8)).unwrap();
        assert_eq!(client.join().unwrap().unwrap(), 8);
    }

    #[test]
    fn reports_workspace_errors() {
        let (events, incoming) = mpsc::channel();
        let server = Server::start(7, 42, events).unwrap();
        let address = server.address.to_string();
        let token = server.token.clone();
        let client = std::thread::spawn(move || request(&address, &token, true));
        let Event::NewSession { reply, .. } = incoming.recv_timeout(TIMEOUT).unwrap() else {
            panic!("Expected new session request")
        };
        reply.send(Err("Session is archived".into())).unwrap();
        assert_eq!(client.join().unwrap().unwrap_err(), "Session is archived");
    }
}
