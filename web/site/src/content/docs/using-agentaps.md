---
title: Work in Agentaps
description: Sessions, split panes, themes, diffs, the terminal, and SSH projects.
---

- **Keep projects and conversations together.** Agentaps saves harness session references and queued prompts. Conversation history stays in the harness and is replayed when you reopen a session. Agent-supplied session titles appear in the desktop header and when you hover over a session in the sidebar. Select the project path beside Diff to move a session to another folder; the agent reconnects there with fresh context, and the previous session remains in the archive. On launch, Agentaps reconnects agents and resumes sessions when they support it. You can archive sessions or reset an agent's context, which archives the previous session. Forking a reply starts a new session with the visible conversation as context.
- **Track pull requests.** The desktop sidebar and session header show the GitHub PR links the agent shared in that session. Select a PR number to open GitHub or the count to see the list. Sessions in one folder can track different PRs, even when you switch branches. For local sessions, a signed-in GitHub CLI adds titles, statuses, and target branches. Right-click a session and select **Refresh Pull Requests** to update its statuses. Agentaps combines up to eight PRs per GitHub.com request, spaces requests at least 30 seconds apart, and keeps cached statuses during failures or rate limits.
- **Copy messages and links.** Hover over a message and select **Copy** to copy its text. In the desktop app, right-click a link in a conversation to copy its address. A **Link copied** confirmation appears. Left-click or middle-click the link to open it.
- **Choose your theme.** Open **Theme** using the settings button at the bottom of the sidebar. Choose Agentaps, System, or a bundled light or dark palette. Agentaps follows the desktop light/dark scheme using its own palettes; bundled presets keep their selected scheme. The choice and zoom are remembered across restarts. On Linux, System follows the current GTK or Qt theme, including desktop settings changes.
- **Review local changes.** Select **Diff** in a conversation to inspect staged and unstaged changes against HEAD. Open files in unified or split view. The diff refreshes as the checkout changes.
- **Open a terminal.** Use the terminal icon or **Ctrl+Shift+T** for a shell below the composer in local macOS and Linux sessions. See the [terminal guide](/terminal/).
- **Use your agent's controls.** Choose a model or reasoning effort when the agent offers them, run its slash commands, and answer ACP form questions in the chat.
- **Work over SSH.** Enter a path such as `ssh://user@server.example/home/user/project` when creating a project. Agentaps runs the agent on that server using your existing SSH configuration and keys. The agent and its ACP adapter must be installed there, and the server's host key must already be known. Try `ssh user@server.example` first. Diff review is currently available for local projects only.
- **Continue in a browser.** Pair a phone browser with the desktop app to read conversations, send prompts, stop turns, and answer permission requests. Agent processes and project files stay on the desktop computer or SSH host.

In the composer, **Enter** sends a prompt and **Ctrl+Enter** inserts a newline. Type `/` for agent commands, `@` to find a project file, or start with `!` to ask the agent to run a shell command. Prompts sent while an agent is busy are queued. **Up/Down** recalls earlier prompts when the composer is empty. Paste an image or drop an image file on the composer to send it with your prompt when the agent accepts images. To attach other files, use **+** under the composer or drop them on it. Text files go to the agent with their contents when it supports embedded context; other files are sent as links.

Use **Record** beside the attachment menu, then **Stop** and Send, to have an audio-capable agent transcribe and answer your spoken request. Recordings stop after two minutes. WAV, MP3, Ogg, FLAC, M4A, and WebM audio files can also be attached directly. Audio controls require the agent to advertise ACP audio support. When support is unavailable for Codex or Claude, hover Record for a link to the corresponding upstream pull request or issue.

## Desktop panes

Open the **•••** menu in any pane, or right-click its background. Choose **Split Right** or **Split Down**, then select a session or create one. You can split the new pane again. To open a sidebar session in a right-hand split, right-click it and choose **Open to the Side**. In session search, **Option/Alt+Enter** opens the highlighted session to the side. **Enter** opens it in the active pane. Selecting a session already on screen focuses its pane.

| To | Gesture |
| --- | --- |
| Swap two panes | Hold **Alt** and left-drag from anywhere in one pane to the center of the other. |
| Move a pane beside, above, or below another | Hold **Alt** and left-drag to the matching edge. The guide shows where the pane will land. |
| Resize panes | Drag a divider, or hold **Alt** and right-drag inside a pane to move its nearest horizontal and vertical dividers. |
| Cancel an Alt drag | Press **Escape** before releasing the mouse button. |

Use **Option** for **Alt** on macOS. Agentaps restores the pane layout and focus on restart. The shared Diff panel follows the active pane.

Hold **Alt** and press an arrow key to focus the adjacent pane. **Alt+H/J/K/L** also moves left, down, up, or right. Change these shortcuts under **Key Bindings** in Settings.

### Terminal panes

On Linux and macOS, choose **New terminal** on the project picker to open a shell directly in that pane. You can also open a terminal from any pane menu. **Split Terminal Right** and **Split Terminal Down** open one in a new pane. The shell starts in the pane’s local project folder, or your home folder when the pane has no project.

The **×** button and **Close Pane** close the view. Its session stays in the sidebar, and a running agent or shell keeps running. **Archive session** archives the session and stops its running agent or shell.

## System tray

Assign `agentaps toggle` to a global shortcut to show or hide the running Agentaps window. On Niri, Agentaps moves to an empty workspace when hidden and returns to the focused workspace when shown. Other Linux desktops use their window manager's minimize and focus controls. The Linux tray icon requires a desktop panel with StatusNotifierItem support.

The tray or menu bar icon offers **Show / Hide Agentaps** and **Quit Agentaps**. A badge marks completed background sessions even when desktop notifications are off. Open each completed conversation or use **Acknowledge Completions** to clear the badge.

## Active time

The clock beside **Mobile Access** shows active time since launch in hours and minutes when the sidebar has room. Hover over the clock to see your totals and tracking status, or select it to open **Settings > Activity** for a more precise breakdown.

Keyboard or pointer input starts the timer in the focused window. It pauses when the window loses focus or after one minute without input. Agentaps saves the accumulated duration on this device. Turn off **Track active time** to stop counting time and hide the sidebar readout. You can still hover over the clock to see your recorded totals.

## Keyboard shortcuts

Keyboard shortcuts use Cmd on macOS and Ctrl elsewhere: **N** starts a new session with the current agent, **Shift+N** picks a folder for a new session, **,** opens settings, **B** toggles the sidebar, **Shift+D** toggles the diff, and **K** searches sessions. **Ctrl+Tab** and **Ctrl+Shift+Tab** move between sessions. **1** to **9** jump to the first nine sessions in the sidebar. **=**, **-**, and **0** zoom in, out, and reset.

Press **Ctrl+T** to start a new session with the current agent and project. Press **Ctrl+W** to archive the current session when focus is outside the terminal. You can change these shortcuts in **Settings → Key bindings**.

## Open sessions from an agent

Agents running locally in Agentaps can invoke `agentaps new-session` from their shell tools to open and select a fresh session with the same project and agent command. The calling session keeps its context and continues running. Agentaps supplies the bundled instructions during session setup when the ACP adapter supports client-provided system prompts. The command requires the local session environment provided to the agent by Agentaps.

Use `agentaps new-session --no-open` to create an empty session in the sidebar while keeping desktop layout and focus. Add `--json` to either mode for machine-readable output such as `{"session_id":123}`.

## Split work into threads

Ask a local agent to split work into threads, and it can start a separate session for each piece. Each thread is a normal session in the sidebar with the same project and agent command, so you can open it, answer its questions, and send it messages. The session that started the threads forms a space with them: when a thread finishes, fails, or needs your input, Agentaps sends that session a report. Work you give a thread yourself is not reported.

Agents use these commands from their shell tools:

| Command | Effect |
| --- | --- |
| `agentaps thread start --title <title> <task>` | Start a thread on a task without changing desktop focus |
| `agentaps thread list` | List the threads this session started and their states |
| `agentaps thread read <id>` | Print a thread's state and last reply |
| `agentaps thread read <id> <first> [<last>]` | Print a range of turns, each one a message to the thread and its reply |
| `agentaps thread send <id> <message>` | Give a thread more work |

Turns count from 1, or back from the end when negative: `read 12 -3` prints the last three turns and `read 12 1 -1` the whole conversation. Tool calls and thoughts are left out, and long texts are shortened when you read several turns.

Use `-` as the task or message to read it from standard input, and `--json` for machine-readable output. A session can only reach the threads it started, and a thread cannot start threads. Every thread loads its own context, including your agent's instructions, plugins, and connectors, so threads suit larger pieces of work. Threads share the project folder, so ask for separate Git worktrees when several of them change files.

