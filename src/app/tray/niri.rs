use crate::desktop_control::WindowCommand;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

// Niri exposes a JSON request/reply protocol on NIRI_SOCKET.
#[derive(Deserialize)]
enum Response {
    Windows(Vec<Window>),
    Workspaces(Vec<Workspace>),
    Handled,
}

#[derive(Deserialize)]
struct Window {
    id: u64,
    pid: Option<u32>,
    workspace_id: Option<u64>,
}

#[derive(Deserialize)]
struct Workspace {
    id: u64,
    idx: u8,
    name: Option<String>,
    output: Option<String>,
    is_active: bool,
    is_focused: bool,
}

pub(super) fn change_visibility(
    path: &Path,
    command: WindowCommand,
    visible: bool,
) -> Result<bool> {
    let stream = UnixStream::connect(path).context("Could not connect to the compositor")?;
    let timeout = Some(Duration::from_millis(250));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    let mut socket = BufReader::new(stream);

    let Response::Windows(windows) = request(&mut socket, "Windows")? else {
        bail!("Expected a window list");
    };
    let mut own_windows = windows
        .iter()
        .filter(|window| window.pid == Some(std::process::id()) && window.workspace_id.is_some());
    let Some(window) = own_windows.next() else {
        return Ok(false);
    };
    if own_windows.next().is_some() {
        bail!("More than one Agentaps window is open");
    }

    let Response::Workspaces(workspaces) = request(&mut socket, "Workspaces")? else {
        bail!("Expected a workspace list");
    };
    let source = workspaces
        .iter()
        .find(|workspace| Some(workspace.id) == window.workspace_id)
        .context("Could not find the Agentaps workspace")?;
    if command == WindowCommand::Toggle && visible && source.is_active {
        // Niri keeps an empty workspace at the end of each occupied output.
        // Moving there without following keeps the same Wayland window alive.
        let destination = empty_workspace(&workspaces, &windows, source)
            .context("Could not find an empty workspace for Agentaps")?;
        move_window(&mut socket, window.id, destination.id)?;
    } else {
        if !source.is_active {
            let destination = workspaces
                .iter()
                .find(|workspace| workspace.is_focused)
                .context("Could not find the focused workspace")?;
            move_window(&mut socket, window.id, destination.id)?;
        }
        action(&mut socket, json!({"FocusWindow": {"id": window.id}}))?;
    }
    Ok(true)
}

fn empty_workspace<'a>(
    workspaces: &'a [Workspace],
    windows: &[Window],
    source: &Workspace,
) -> Option<&'a Workspace> {
    workspaces
        .iter()
        .filter(|workspace| {
            workspace.output == source.output
                && !workspace.is_active
                && workspace.name.is_none()
                && windows
                    .iter()
                    .all(|window| window.workspace_id != Some(workspace.id))
        })
        .max_by_key(|workspace| workspace.idx)
}

fn move_window(socket: &mut BufReader<UnixStream>, id: u64, workspace: u64) -> Result<()> {
    action(
        socket,
        json!({"MoveWindowToWorkspace": {
            "window_id": id,
            "reference": {"Id": workspace},
            "focus": false
        }}),
    )
}

fn action(socket: &mut BufReader<UnixStream>, action: serde_json::Value) -> Result<()> {
    match request(socket, json!({"Action": action}))? {
        Response::Handled => Ok(()),
        _ => bail!("Expected an action acknowledgment"),
    }
}

fn request(socket: &mut BufReader<UnixStream>, message: impl Serialize) -> Result<Response> {
    let mut line = serde_json::to_vec(&message)?;
    line.push(b'\n');
    socket.get_mut().write_all(&line)?;
    let mut reply = String::new();
    socket.take(4 * 1024 * 1024).read_line(&mut reply)?;
    serde_json::from_str::<Result<Response, String>>(&reply)?.map_err(anyhow::Error::msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_on_an_empty_unnamed_workspace_on_the_same_output() {
        let workspace = |id, idx, output: &str, is_active, name: Option<&str>| Workspace {
            id,
            idx,
            name: name.map(str::to_owned),
            output: Some(output.to_owned()),
            is_active,
            is_focused: false,
        };
        let workspaces = [
            workspace(1, 1, "DP-1", true, None),
            workspace(2, 2, "DP-1", false, None),
            workspace(3, 3, "DP-1", false, None),
            workspace(4, 4, "DP-1", false, Some("reserved")),
            workspace(5, 5, "DP-2", false, None),
        ];
        let windows = [Window {
            id: 1,
            pid: None,
            workspace_id: Some(3),
        }];

        let destination = empty_workspace(&workspaces, &windows, &workspaces[0]).unwrap();
        assert_eq!(destination.id, 2);
    }
}
