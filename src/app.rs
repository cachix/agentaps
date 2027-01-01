use crate::acp::{Connection, Event};
use crate::config::{
    AgentConfig, ChatEntry, ChatFile, ChatImage, Config, KnownAgent, ProjectConfig, Prompt, Role,
    SavedAgent, SendKey, SlashCommand, ThemeSource,
};
use crate::diff_view::{File as DiffFile, Presentation as DiffPresentation};
use crate::discovery::{AgentChoice, installed_agents, known_agent, score};
use crate::file_search::{FileSearch, scan_project};
use crate::folder_search::FolderSearch;
use crate::images::ImageStore;
use crate::project_marker::{Color as ProjectColor, MarkerOverrides, ProjectIcon, ProjectMarker};
use crate::theme::*;
use crate::{config, theme};
#[cfg(test)]
use agent_client_protocol_schema::ProtocolVersion;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName,
    button::{Button, ButtonVariants},
    input::{
        Enter, Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveUp, Position,
        Textarea, TextareaState,
    },
    menu::{DropdownMenu, PopupMenuItem},
    text::{TextView, TextViewStyle},
    theme::Theme,
    tooltip::Tooltip,
};
use gpui_kit::{
    App, Bounds, Context, DragMoveEvent, Entity, Focusable, IntoElement, KeyBinding, KeyDownEvent,
    ListAlignment, ListState, MouseButton, PathPromptOptions, Render, StatefulInteractiveElement,
    Subscription, Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, relative,
    rems, rgb, size,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

mod activity;
mod advance;
mod agent;
mod attachments;
mod clone;
mod diff_review;
mod file_preview;
mod panes;
mod state;
use state::*;
mod assets;
mod elicitation;
mod key_bindings;
mod mobile;
mod notifications;
mod pull_requests;
mod render;
mod reply;
mod sessions;
mod settings;
use key_bindings::Shortcut;
#[cfg(all(
    feature = "rio-terminal",
    any(target_os = "linux", target_os = "macos")
))]
mod terminal;
#[cfg(test)]
mod tests;
mod tool_activity;
mod tray;

use self::{agent::*, elicitation::*, tool_activity::*};
use crate::session::*;
use assets::{AppAssets, agent_icon};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Notice {
    Info(String),
    Error(String),
}

impl Notice {
    fn message(&self) -> &str {
        match self {
            Self::Info(message) | Self::Error(message) => message,
        }
    }
}

enum DiffData {
    Full(
        Vec<DiffFile>,
        Vec<(usize, usize)>,
        Vec<gpui_kit::component::diff::DiffFile>,
    ),
    Counts(Option<(usize, usize)>),
}

type DiffLoadResult = Result<DiffData, String>;

enum SyncUpdate {
    Counts(PathBuf, Option<String>, Option<(usize, usize)>),
    OperationFinished {
        path: PathBuf,
        host: Option<String>,
        action: crate::git_sync::SyncAction,
        result: Result<(usize, usize), String>,
        counts: Option<(usize, usize)>,
    },
    Finished,
}

fn move_sidebar_id<T: Copy + PartialEq>(order: &mut Vec<T>, dragged: T, target: T) -> bool {
    let Some(from) = order.iter().position(|id| *id == dragged) else {
        return false;
    };
    let Some(to) = order.iter().position(|id| *id == target) else {
        return false;
    };
    if from == to {
        return false;
    }
    order.remove(from);
    let target_index = order.iter().position(|id| *id == target).unwrap();
    let insert_at = if from < to {
        target_index + 1
    } else {
        target_index
    };
    order.insert(insert_at, dragged);
    true
}

actions!(
    workspace,
    [
        QuickOpen,
        NewSession,
        ArchiveSession,
        OpenSettings,
        ToggleSidebar,
        ToggleDiff,
        SearchSessions,
        NextSession,
        PreviousSession,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        Minimize,
        ZoomWindow,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
    ]
);

// Font sizes of the gpui-component dark theme that theme::apply installs.
// Zoom scales the UI by editing these on the global Theme, because the
// gpui-component Root plugin resets window rem_size to theme.font_size
// before every frame, discarding direct window.set_rem_size calls.
const APP_IDENTIFIER: &str = "dev.agentaps.app";
const DEFAULT_WEB_CONNECT_URL: &str = "https://agentaps.dev/";
const BASE_FONT_SIZE: f32 = 16.;
const BASE_MONO_FONT_SIZE: f32 = 13.;
const MIN_FONT_SCALE: f32 = 0.75;
const MAX_FONT_SCALE: f32 = 2.0;
const FONT_SCALE_STEP: f32 = 0.1;
const ZOOM_NOTICE_TIMEOUT: Duration = Duration::from_millis(1500);

pub(crate) fn set_theme_font_scale(theme: &mut Theme, scale: f32) {
    theme.font_size = px(BASE_FONT_SIZE * scale);
    theme.mono_font_size = px(BASE_MONO_FONT_SIZE * scale);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SessionLocation {
    project_index: usize,
    agent_index: usize,
}

fn session_search_score(
    query: &str,
    path: &Path,
    branch: &str,
    agent: &str,
    title: Option<&str>,
) -> Option<i32> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    agentaps_control_protocol::sidebar::session_search_score(
        query,
        &name,
        &path.to_string_lossy(),
        branch,
        agent,
        title,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerStep {
    Folders,
    CloneRepository,
    ChangeFolder { session: SessionLocation },
    Agents { project_index: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkspaceView {
    Empty,
    Conversation(SessionLocation),
    Archive {
        return_to: Option<SessionLocation>,
    },
    NewSession {
        step: PickerStep,
        return_to: Option<SessionLocation>,
    },
}

impl WorkspaceView {
    fn highlighted_session(self) -> Option<SessionLocation> {
        match self {
            Self::Conversation(session) => Some(session),
            _ => None,
        }
    }

    fn return_to(self) -> Option<SessionLocation> {
        match self {
            Self::Conversation(session) => Some(session),
            Self::Archive { return_to } | Self::NewSession { return_to, .. } => return_to,
            Self::Empty => None,
        }
    }

    fn displayed_session(self) -> Option<SessionLocation> {
        match self {
            Self::Conversation(session) => Some(session),
            Self::Archive { return_to } => return_to,
            Self::Empty | Self::NewSession { .. } => None,
        }
    }

    fn open_picker(self, step: PickerStep) -> Self {
        Self::NewSession {
            step,
            return_to: self.return_to(),
        }
    }

    fn toggle_archive(self) -> Self {
        match self {
            Self::Archive { return_to } => return_to.map(Self::Conversation).unwrap_or(Self::Empty),
            _ => Self::Archive {
                return_to: self.return_to(),
            },
        }
    }

    fn session_archived(self, archived: SessionLocation, next: Option<SessionLocation>) -> Self {
        match self {
            Self::Conversation(session) if session == archived => {
                next.map(Self::Conversation).unwrap_or(Self::Empty)
            }
            Self::Archive {
                return_to: Some(session),
            } if session == archived => Self::Archive { return_to: next },
            Self::NewSession {
                step: PickerStep::ChangeFolder { session },
                ..
            } if session == archived => Self::NewSession {
                step: PickerStep::Folders,
                return_to: next,
            },
            Self::NewSession {
                step,
                return_to: Some(session),
            } if session == archived => Self::NewSession {
                step,
                return_to: next,
            },
            _ => self,
        }
    }
}

#[derive(Clone, Copy)]
enum SlashAction {
    Up,
    Down,
    Complete,
    Dismiss,
}

fn cursor_byte_offset(text: &str, position: Position) -> usize {
    let mut offset = 0;
    for (line, content) in text.split_inclusive('\n').enumerate() {
        if line == position.line as usize {
            let mut column = 0;
            for (index, character) in content.char_indices() {
                if column >= position.character as usize {
                    return offset + index;
                }
                column += character.len_utf16();
            }
            return offset + content.len();
        }
        offset += content.len();
    }
    text.len()
}

fn file_mention(text: &str, cursor: Position) -> Option<(std::ops::Range<usize>, &str)> {
    let end = cursor_byte_offset(text, cursor);
    let before = &text[..end];
    let token_start = before
        .rmatch_indices(char::is_whitespace)
        .next()
        .map_or(0, |(index, whitespace)| index + whitespace.len());
    let token = &before[token_start..];
    let at = token.rfind('@')? + token_start;
    if at > 0
        && !text[..at]
            .chars()
            .last()
            .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{' | '"' | '\''))
    {
        return None;
    }
    let rest = &text[end..];
    let suffix_len = rest
        .find(|character: char| {
            character.is_whitespace() || matches!(character, ',' | ')' | ']' | '}' | '"' | '\'')
        })
        .unwrap_or(rest.len());
    Some((at..end + suffix_len, &text[at + 1..end]))
}

fn completed_file_text(
    text: &str,
    range: std::ops::Range<usize>,
    file: &str,
) -> (String, Position) {
    let following_space = text[range.end..].starts_with(' ');
    let replacement = format!("@{file}{}", if following_space { "" } else { " " });
    let mut completed = text.to_owned();
    completed.replace_range(range.start..range.end, &replacement);
    let cursor = range.start + replacement.len() + usize::from(following_space);
    let before = &completed[..cursor];
    let line = before.bytes().filter(|byte| *byte == b'\n').count() as u32;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .encode_utf16()
        .count() as u32;
    (completed, Position::new(line, column))
}

struct ProjectView {
    path: PathBuf,
    ssh_host: Option<String>,
    marker: MarkerOverrides,
    branch: String,
    sync_counts: Option<(usize, usize)>,
    agents: Vec<AgentView>,
}

impl ProjectView {
    fn automatic_marker(&self) -> ProjectMarker {
        ProjectMarker::for_folder(&self.path, self.ssh_host.as_deref())
    }

    fn resolved_marker(&self) -> ProjectMarker {
        self.marker.resolve(self.automatic_marker())
    }

    fn display_path(&self) -> String {
        self.ssh_host.as_ref().map_or_else(
            || self.path.display().to_string(),
            |host| crate::remote::project_label(host, &self.path),
        )
    }
}

#[derive(Clone)]
struct AgentDrag {
    project_index: usize,
    id: u64,
    label: String,
    order_index: usize,
}

impl Render for AgentDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        div()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(palette.color(SELECTED))
            .text_sm()
            .text_color(palette.color(TEXT))
            .child(self.label.clone())
    }
}

#[derive(Clone)]
struct ProjectDrag {
    project_index: usize,
    order_index: usize,
    label: String,
}

impl Render for ProjectDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        div()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(palette.color(SELECTED))
            .text_sm()
            .text_color(palette.color(TEXT))
            .child(self.label.clone())
    }
}

#[derive(Clone)]
struct SidebarResize;

impl Render for SidebarResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChatRowKind {
    Empty,
    Message {
        index: usize,
        part: usize,
    },
    Thoughts {
        start: usize,
        end: usize,
        count: usize,
    },
    Tools(usize, usize),
    Queued(usize),
    Permission(usize),
    Elicitation(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ChatRow {
    kind: ChatRowKind,
    signature: u64,
}

struct PromptRecall {
    agent_id: u64,
    index: usize,
    draft: String,
    displayed: String,
}

impl PromptRecall {
    fn step(
        state: &mut Option<Self>,
        agent_id: u64,
        history: &[String],
        current: &str,
        up: bool,
    ) -> Option<String> {
        if history.is_empty() {
            return None;
        }
        if state
            .as_ref()
            .is_some_and(|recall| recall.agent_id != agent_id)
        {
            *state = None;
        }
        if state.is_none() {
            if !up {
                return None;
            }
            *state = Some(Self {
                agent_id,
                index: history.len(),
                draft: current.to_owned(),
                displayed: current.to_owned(),
            });
        }
        let recall = state.as_mut().unwrap();
        recall.index = if up {
            recall.index.saturating_sub(1)
        } else {
            (recall.index + 1).min(history.len())
        };
        recall.displayed = if recall.index == history.len() {
            recall.draft.clone()
        } else {
            history[recall.index].clone()
        };
        Some(recall.displayed.clone())
    }
}

struct Workspace {
    workspace_focus: gpui_kit::FocusHandle,
    pane_focus: gpui_kit::FocusHandle,
    pane_area_bounds: std::rc::Rc<std::cell::Cell<Bounds<gpui_kit::Pixels>>>,
    pane_scroll: gpui_kit::ScrollHandle,
    pane_gesture: Option<panes::PaneGesture>,
    pane_layout: crate::panes::Layout,
    pane_id: u64,
    advance: advance::AutoAdvance,
    next_pane_id: u64,
    inactive_panes: HashMap<u64, panes::PaneState>,
    pane_bounds: HashMap<u64, std::rc::Rc<std::cell::Cell<Bounds<gpui_kit::Pixels>>>>,
    projects: Vec<ProjectView>,
    view: WorkspaceView,
    sidebar_order: Vec<u64>,
    nested_sidebar: bool,
    collapsed_projects: HashSet<usize>,
    project_order: Vec<usize>,
    sidebar_fraction: f32,
    sidebar_hidden: bool,
    font_scale: f32,
    theme_choice: crate::appearance::Choice,
    send_key: SendKey,
    key_bindings: BTreeMap<String, String>,
    reduced_motion: bool,
    font: Option<String>,
    diff_layout: DiffPresentation,
    notifications: bool,
    pending_completions: HashSet<u64>,
    tray: Option<tray::StatusTray>,
    #[cfg(target_os = "linux")]
    notification_service: crate::system_notifications::Service,
    claude_executable: Option<String>,
    agent_executables: BTreeMap<KnownAgent, String>,
    saved_agents: Vec<SavedAgent>,
    last_picked_agent: Option<SavedAgent>,
    web_connect_url: Option<String>,
    theme_source: ThemeSource,
    settings: Option<settings::SettingsPage>,
    activity: activity::Activity,
    session_composers: HashMap<u64, Entity<TextareaState>>,
    #[cfg(all(
        feature = "rio-terminal",
        any(target_os = "linux", target_os = "macos")
    ))]
    terminals: HashMap<u64, terminal::SessionTerminal>,
    draft_images: HashMap<u64, Vec<ChatImage>>,
    draft_files: HashMap<u64, Vec<ChatFile>>,
    voice_recording: Option<crate::audio::Recording>,
    conversation: ConversationState,
    next_agent_id: u64,
    events_tx: Sender<Event>,
    events_rx: Receiver<Event>,
    deferred_connections: Vec<u64>,
    deferred_connections_deadline: Option<Instant>,
    picker: PickerState,
    sidebar_selection: usize,
    sidebar_active_only: bool,
    sidebar_search: Entity<InputState>,
    sidebar_search_origin: Option<u64>,
    mobile_access: MobileState,
    diff: DiffState,
    file_preview: Option<file_preview::FilePreview>,
    sync: SyncState,
    pull_requests: pull_requests::PullRequests,
    persistence: crate::persistence::Persistence,
    images: ImageStore,
    notice: Option<Notice>,
    zoom_notice_generation: u64,
    _subscriptions: Vec<Subscription>,
}

fn branch(path: &Path) -> String {
    branch_with(path, |_, _| {})
}

fn branch_with(
    path: &Path,
    observe: impl FnOnce(&gix::Repository, &gix::refs::FullNameRef),
) -> String {
    if let Ok(repo) = gix::discover(path) {
        if let Ok(Some(name)) = repo.head_name() {
            observe(&repo, name.as_ref());
            return name.shorten().to_string();
        }
        if let Ok(id) = repo.head_id() {
            return id.shorten_or_id().to_string();
        }
    }
    "no git branch".into()
}

fn compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}m", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.0}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

fn enter_sends_prompt(send_key: SendKey, action: &Enter) -> bool {
    match send_key {
        SendKey::ShiftEnter => !action.secondary && action.shift,
        SendKey::CtrlEnter => action.secondary,
        SendKey::Enter | SendKey::AltEnter => false,
    }
}

fn is_alt_enter(keystroke: &gpui_kit::Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    keystroke.key == "enter" && modifiers.alt && !modifiers.shift && !modifiers.secondary()
}

fn agent_choices(
    saved_agents: &[SavedAgent],
    executables: &BTreeMap<KnownAgent, String>,
) -> Vec<AgentChoice> {
    saved_agents
        .iter()
        .map(|agent| AgentChoice {
            name: agent.name.clone(),
            detail: "Saved in settings".into(),
            command: agent.command.clone(),
        })
        .chain(installed_agents(executables))
        .collect()
}

fn submitted_prompt(value: &str) -> String {
    value.strip_suffix('\n').unwrap_or(value).to_owned()
}

fn slash_query(draft: &str) -> Option<&str> {
    let query = draft.strip_prefix('/')?;
    if query.chars().any(char::is_whitespace) {
        None
    } else {
        Some(query)
    }
}

fn matching_slash_commands(commands: &[SlashCommand], draft: &str) -> Vec<SlashCommand> {
    let Some(query) = slash_query(draft) else {
        return Vec::new();
    };
    let query = query.to_lowercase();
    commands
        .iter()
        .filter(|command| command.name.to_lowercase().starts_with(&query))
        .take(8)
        .cloned()
        .collect()
}

fn completed_slash_text(command: &SlashCommand) -> String {
    let suffix = if command.input_hint().is_some() {
        " "
    } else {
        ""
    };
    format!("/{}{suffix}", command.name)
}

impl Workspace {
    fn subscribe_composer(
        &mut self,
        composer: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._subscriptions.push(cx.subscribe_in(
            composer,
            window,
            |this, input, event: &InputEvent, window, cx| {
                let Some(pane_id) = this.composer_pane(input) else {
                    return;
                };
                if !matches!(
                    event,
                    InputEvent::Focus
                        | InputEvent::Change
                        | InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                ) {
                    return;
                }
                // Clearing a submitted draft can deliver Change after focus has moved.
                if this.advance.enabled
                    && matches!(event, InputEvent::Change)
                    && pane_id != this.pane_layout.focused
                    && !input.read(cx).focus_handle(cx).is_focused(window)
                {
                    return;
                }
                this.activate_pane(pane_id, cx);
                match event {
                    InputEvent::Change => {
                        if this
                            .conversation
                            .prompt_recall
                            .as_ref()
                            .is_some_and(|recall| {
                                recall.displayed
                                    != this.conversation.composer.read(cx).value().as_ref()
                            })
                        {
                            this.conversation.prompt_recall = None;
                        }
                        this.conversation.slash_selection = 0;
                        this.conversation.slash_dismissed = false;
                        this.conversation.file_selection = 0;
                        this.conversation.file_dismissed = false;
                        this.update_file_query(cx);
                        this.prepare_advance(window, cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } if this.composer_submits_on_enter() => this.send_prompt(window, cx),
                    _ => {}
                }
            },
        ));
    }

    fn set_view(&mut self, view: WorkspaceView, window: &mut Window, cx: &mut Context<Self>) {
        if let WorkspaceView::Conversation(session) = view {
            let agent_id = self.projects[session.project_index].agents[session.agent_index]
                .config
                .id;
            if let Some(id) = self.saved_pane_layout().root.pane_for_session(agent_id)
                && id != self.pane_id
            {
                self.activate_pane(id, cx);
            }
        }
        self.set_pane_view(view, window, cx);
    }

    fn set_pane_view(&mut self, view: WorkspaceView, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            view,
            WorkspaceView::NewSession {
                step: PickerStep::CloneRepository,
                ..
            }
        ) {
            self.picker.clone.task = None;
        }
        self.finish_rename_session(true, cx);
        if let WorkspaceView::Conversation(session) = view {
            self.collapsed_projects.remove(&session.project_index);
        }
        if let Some(session) = view.displayed_session() {
            let agent_id = self.projects[session.project_index].agents[session.agent_index]
                .config
                .id;
            if !self.session_composers.contains_key(&agent_id) {
                let composer =
                    if !self.session_composers.values().any(|composer| {
                        composer.entity_id() == self.conversation.composer.entity_id()
                    }) {
                        self.conversation.composer.clone()
                    } else {
                        let composer = ConversationState::new_composer(
                            self.composer_submits_on_enter(),
                            window,
                            cx,
                        );
                        self.subscribe_composer(&composer, window, cx);
                        composer
                    };
                self.session_composers.insert(agent_id, composer);
            }
            let composer = self.session_composers[&agent_id].clone();
            if self.conversation.composer.entity_id() != composer.entity_id() {
                self.conversation.max_rows = 0;
            }
            self.conversation.composer = composer;
            if self.deferred_connections.contains(&agent_id) {
                self.connect(session.project_index, session.agent_index);
            }
        }
        if self.view.displayed_session() != view.displayed_session() {
            self.conversation.prompt_recall = None;
            self.advance.claim(self.pane_id);
        }
        let project_index = view
            .displayed_session()
            .map(|session| session.project_index);
        // Diff data belongs to the checkout, so another session in the same
        // project can retain it. Inactive pane changes must leave it alone.
        if self.pane_id == self.pane_layout.focused
            && self
                .view
                .displayed_session()
                .map(|session| session.project_index)
                != project_index
        {
            self.clear_clean_file();
            self.diff.request_id += 1;
            self.diff.loading = false;
            self.diff.counts = None;
            self.diff.set_source_files(Vec::new());
            self.diff.file_stats.clear();
            self.diff.error = None;
            self.diff
                .viewer
                .update(cx, |state, cx| state.set_files([], cx));
        }
        let file_search_project = view.displayed_session().and_then(|session| {
            let project = &self.projects[session.project_index];
            (!project.agents[session.agent_index].config.terminal).then_some(session.project_index)
        });
        if self.conversation.file_search_project != file_search_project {
            self.conversation.file_search_project = file_search_project;
            self.conversation.file_scan_generation += 1;
            let generation = self.conversation.file_scan_generation;
            self.conversation.file_selection = 0;
            self.conversation.file_dismissed = false;
            self.conversation.file_search = file_search_project.map(|index| {
                let project = &self.projects[index];
                let search = FileSearch::new();
                let injector = search.injector();
                let root = project.path.clone();
                let host = project.ssh_host.clone();
                let sender = self.conversation.file_scan_tx.clone();
                std::thread::spawn(move || {
                    if let Some(host) = host {
                        crate::file_search::scan_remote_project(&root, &host, &injector);
                    } else {
                        scan_project(&root, &injector);
                    }
                    let _ = sender.send(generation);
                });
                search
            });
        }
        if matches!(self.view, WorkspaceView::Archive { .. })
            != matches!(view, WorkspaceView::Archive { .. })
        {
            self.sidebar_selection = 0;
        }
        self.view = view;
        self.pane_layout.root = self.saved_pane_layout().root;
        self.persistence.dirty = true;
        if self.pane_id == self.pane_layout.focused {
            if self.view == WorkspaceView::Empty {
                window.focus(&self.workspace_focus, cx);
            }
            self.mark_displayed_agent_viewed();
        }
    }

    fn open_diff(&mut self, project_index: usize, cx: &mut Context<Self>) {
        if self.projects[project_index].ssh_host.is_some() {
            self.notice = Some(Notice::Info(
                "Diff review for SSH projects is not available yet".into(),
            ));
            cx.notify();
            return;
        }
        if !self.can_replace_file(cx) {
            return;
        }
        if self.file_preview.take().is_some() && self.diff.visible {
            cx.notify();
            return;
        }
        self.diff.visible = true;
        self.diff.set_source_files(Vec::new());
        self.diff.file_stats.clear();
        self.diff
            .viewer
            .update(cx, |state, cx| state.set_files([], cx));
        self.refresh_diff(project_index, cx);
    }

    fn close_diff(&mut self) {
        self.diff.visible = false;
    }

    fn refresh_diff(&mut self, project_index: usize, cx: &mut Context<Self>) {
        self.diff.request_id += 1;
        let request_id = self.diff.request_id;
        let path = self.projects[project_index].path.clone();
        let visible = self.diff.visible;
        let tx = self.diff.tx.clone();
        self.diff.loading = true;
        self.diff.error = None;
        std::thread::spawn(move || {
            let result = if visible {
                crate::git_diff::load(&path).and_then(|files| {
                    let stats = files.iter().map(crate::diff_view::stats).collect();
                    let documents = crate::diff_view::component_files(&files)?;
                    Ok(DiffData::Full(files, stats, documents))
                })
            } else {
                crate::git_diff::line_counts(&path).map(DiffData::Counts)
            };
            let _ = tx.send((request_id, result));
        });
        cx.notify();
    }

    fn set_diff_presentation(
        &mut self,
        presentation: crate::diff_view::Presentation,
        cx: &mut Context<Self>,
    ) {
        self.diff.presentation = presentation;
        self.diff
            .viewer
            .update(cx, |state, cx| state.set_mode(presentation.mode(), cx));
        cx.notify();
    }

    fn mark_displayed_agent_viewed(&mut self) {
        if !self.advance.enabled
            && self.settings.is_none()
            && let Some(session) = self.view.displayed_session()
        {
            self.projects[session.project_index].agents[session.agent_index].mark_viewed();
        }
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let picker_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search recent folders or enter a local or SSH path…")
        });
        let sidebar_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search sessions…"));
        let mobile_provider_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("keyring, onepassword, or provider URI")
        });
        let _subscriptions = vec![
            cx.subscribe_in(
                &mobile_provider_input,
                window,
                |this, _, event: &InputEvent, _, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        this.use_mobile_provider(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &sidebar_search,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.sidebar_selection = 0;
                        cx.notify();
                    }
                    InputEvent::Focus => {
                        this.sidebar_search_origin = Some(this.pane_layout.focused);
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        this.sidebar_search_origin = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } if !this.shortcut_customized(Shortcut::Confirm) => {
                        this.confirm_sidebar_session(window, cx);
                    }
                    _ => {}
                },
            ),
        ];
        let (events_tx, events_rx) = mpsc::channel();
        let (diff_tx, diff_rx) = mpsc::channel();
        let (diff_watch_tx, diff_watch_rx) = mpsc::channel();
        let (diff_watcher_tx, diff_watcher_rx) = mpsc::channel();
        let (sync_tx, sync_rx) = mpsc::channel();
        let (mobile_start_tx, mobile_start_rx) = mpsc::channel();
        let (config, migrate_config, notice) = match config::load() {
            Ok((config, migrate)) => (config, migrate, None),
            Err(error) => (
                Config::default(),
                false,
                Some(Notice::Error(format!("Could not load config: {error}"))),
            ),
        };
        // Avoid overwriting an unreadable config just because activity was recorded.
        let activity = activity::Activity::new(
            config.activity_tracking,
            notice.is_none().then_some(config.active_time_ms),
        );
        let images = ImageStore::open();
        images.remove_unused(&config);
        let next_agent_id = config
            .projects
            .iter()
            .flat_map(|project| &project.agents)
            .map(|agent| agent.id)
            .max()
            .unwrap_or(0)
            + 1;
        let saved_layout = config.pane_layout;
        let mut sidebar_order = config.sidebar_order;
        let sidebar_fraction = if config.sidebar_fraction.is_finite() {
            config.sidebar_fraction.clamp(0.1, 0.7)
        } else {
            0.2
        };
        let font_scale = if config.font_scale.is_finite() {
            config.font_scale.clamp(MIN_FONT_SCALE, MAX_FONT_SCALE)
        } else {
            1.0
        };
        let theme_choice = config.theme;
        crate::appearance::set_font(config.font.clone().map(Into::into), cx);
        crate::theming::set_source(config.theme_source, cx);
        if let Err(error) = crate::appearance::select(theme_choice, font_scale, cx) {
            eprintln!("could not apply theme: {error:#}");
        }
        cx.set_reduce_motion(config.reduced_motion);
        let composer = ConversationState::new_composer(
            config.send_key == SendKey::Enter
                && !config.key_bindings.contains_key(Shortcut::Send.id()),
            window,
            cx,
        );
        let projects: Vec<ProjectView> = config
            .projects
            .into_iter()
            .map(|project| ProjectView {
                marker: project.marker,
                branch: project
                    .ssh_host
                    .clone()
                    .unwrap_or_else(|| branch(&project.path)),
                sync_counts: None,
                path: project.path,
                ssh_host: project.ssh_host,
                agents: project
                    .agents
                    .into_iter()
                    .map(|agent| AgentView::new(agent, images.clone()))
                    .collect(),
            })
            .collect();
        let agent_ids: Vec<u64> = projects
            .iter()
            .flat_map(|project| project.agents.iter().map(|agent| agent.config.id))
            .collect();
        let mut seen = std::collections::HashSet::new();
        sidebar_order.retain(|id| agent_ids.contains(id) && seen.insert(*id));
        for id in agent_ids {
            if seen.insert(id) {
                sidebar_order.push(id);
            }
        }
        let mut recent_folders: Vec<PathBuf> = projects
            .iter()
            .map(|project| PathBuf::from(project.display_path()))
            .collect();
        if let Ok(cwd) = std::env::current_dir().and_then(|path| path.canonicalize())
            && !recent_folders.contains(&cwd)
        {
            recent_folders.insert(0, cwd);
        }
        let folder_search = FolderSearch::new(recent_folders);
        let mut this = Self {
            workspace_focus: cx.focus_handle(),
            pane_focus: cx.focus_handle(),
            pane_area_bounds: Default::default(),
            pane_scroll: Default::default(),
            pane_gesture: None,
            pane_layout: crate::panes::Layout::default(),
            pane_id: 1,
            advance: advance::AutoAdvance::new(config.auto_advance),
            next_pane_id: 2,
            inactive_panes: HashMap::new(),
            pane_bounds: HashMap::new(),
            projects,
            view: WorkspaceView::Empty,
            sidebar_order,
            nested_sidebar: config.nested_sidebar,
            collapsed_projects: HashSet::new(),
            project_order: Vec::new(),
            sidebar_fraction,
            sidebar_hidden: config.sidebar_hidden,
            font_scale,
            theme_choice,
            send_key: config.send_key,
            key_bindings: key_bindings::validated(config.key_bindings, config.send_key),
            reduced_motion: config.reduced_motion,
            font: config.font.clone(),
            diff_layout: config.diff_layout,
            notifications: config.notifications,
            pending_completions: HashSet::new(),
            tray: None,
            #[cfg(target_os = "linux")]
            notification_service: crate::system_notifications::Service::default(),
            claude_executable: config.claude_executable.clone(),
            agent_executables: config.agent_executables.clone(),
            saved_agents: config.saved_agents.clone(),
            last_picked_agent: config.last_picked_agent,
            web_connect_url: config.web_connect_url.clone(),
            theme_source: config.theme_source,
            settings: None,
            session_composers: HashMap::new(),
            #[cfg(all(
                feature = "rio-terminal",
                any(target_os = "linux", target_os = "macos")
            ))]
            terminals: HashMap::new(),
            draft_images: HashMap::new(),
            draft_files: HashMap::new(),
            voice_recording: None,
            conversation: ConversationState::new(
                composer,
                window,
                font_scale,
                config.thoughts_expanded,
                config.tool_activity_expanded,
            ),
            next_agent_id,
            events_tx,
            events_rx,
            deferred_connections: Vec::new(),
            deferred_connections_deadline: None,
            picker: PickerState {
                clone: clone::ClonePicker::new(window, cx),
                folder_search,
                folder_dialog_open: false,
                available_agents: agent_choices(&config.saved_agents, &config.agent_executables),
                selection: 0,
                input: picker_input,
            },
            sidebar_selection: 0,
            sidebar_active_only: false,
            sidebar_search,
            sidebar_search_origin: None,
            mobile_access: MobileState {
                provider_input: mobile_provider_input,
                server: None,
                start_tx: mobile_start_tx,
                start_rx: mobile_start_rx,
                loading: false,
                endpoint_id: None,
                pairing_visible: false,
                revoke_confirm: None,
                provider_prompt: None,
                qr: None,
                last_snapshot: None,
            },
            file_preview: None,
            diff: DiffState {
                pane_counts: Default::default(),
                visible: false,
                comments: HashMap::new(),
                presentation: config.diff_layout,
                viewer: cx.new(|cx| {
                    gpui_kit::component::diff::DiffState::new([], cx)
                        .with_mode(config.diff_layout.mode())
                }),
                tx: diff_tx,
                rx: diff_rx,
                request_id: 0,
                watch_tx: diff_watch_tx,
                watch_rx: diff_watch_rx,
                watcher_tx: diff_watcher_tx,
                watcher_rx: diff_watcher_rx,
                watch_generation: 0,
                watched_project: None,
                watcher: None,
                refresh_due: None,
                first_change_at: None,
                poll_at: None,
                loading: false,
                error: None,
                counts: None,
                files: Vec::new(),
                file_stats: Vec::new(),
            },
            sync: SyncState {
                tx: sync_tx,
                rx: sync_rx,
                loading: false,
                in_progress: HashSet::new(),
                refresh_pending: HashSet::new(),
                last_remote_sync: Instant::now() - Duration::from_secs(30),
                last_upstream_fetch: Instant::now() - Duration::from_secs(300),
            },
            pull_requests: pull_requests::PullRequests::default(),
            persistence: crate::persistence::Persistence::new(migrate_config),
            activity,
            images,
            notice,
            zoom_notice_generation: 0,
            _subscriptions,
        };
        #[cfg(not(target_os = "linux"))]
        this._subscriptions
            .push(cx.observe_window_appearance(window, |_, window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
                crate::theming::set_input_background(Theme::global(cx).input_background(), cx);
                crate::appearance::system_changed(cx);
            }));
        this._subscriptions
            .push(cx.observe(&this.diff.viewer, |_, _, cx| cx.notify()));
        this.sync_composer_send_key(cx);
        this._subscriptions
            .push(cx.observe_window_activation(window, |this, window, cx| {
                this.pause_activity_if_inactive(window, cx);
                if !window.is_window_active() {
                    this.cancel_pane_gesture(cx);
                }
            }));
        let shortcut_workspace = cx.entity().downgrade();
        let shortcut_window = window.window_handle();
        this._subscriptions
            .push(cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() == shortcut_window {
                    let _ = shortcut_workspace.update(cx, |this, cx| {
                        this.record_activity(window, cx);
                        if event.keystroke.key == "escape" && this.cancel_pane_gesture(cx) {
                            cx.stop_propagation();
                        } else {
                            this.intercept_shortcut(event, window, cx);
                        }
                    });
                }
            }));
        this._subscriptions
            .push(cx.observe_window_visibility(window, |this, _, window, cx| {
                this.pause_activity_if_inactive(window, cx);
            }));
        this._subscriptions.push(cx.on_app_quit(|this, _| {
            this.save_on_exit();
            this.persistence.finish();
            std::future::ready(())
        }));
        let picker_input = this.picker.input.clone();
        this.subscribe_picker(&picker_input, window, cx);
        let clone_name = this.picker.clone.name.clone();
        this.subscribe_clone_name(&clone_name, window, cx);
        let composer = this.conversation.composer.clone();
        this.subscribe_composer(&composer, window, cx);
        let workspace = cx.entity().downgrade();
        let window_handle = window.window_handle();
        cx.on_system_notification_response(move |response, cx| {
            let workspace = workspace.clone();
            window_handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |this, cx| {
                        this.open_notified_session(&response.tag, window, cx)
                    })
                })
                .ok();
        });
        this._subscriptions
            .push(cx.observe_window_bounds(window, |this, window, cx| {
                (
                    this.conversation.viewport_height,
                    this.conversation.base_line_height,
                ) = ConversationState::composer_geometry(window);
                this.conversation.resize_composers(this.font_scale, cx);
            }));
        let mut selected = None;
        for project_index in 0..this.projects.len() {
            for agent_index in 0..this.projects[project_index].agents.len() {
                if this.projects[project_index].agents[agent_index]
                    .config
                    .archived
                {
                    continue;
                }
                this.deferred_connections
                    .push(this.projects[project_index].agents[agent_index].config.id);
                selected.get_or_insert(SessionLocation {
                    project_index,
                    agent_index,
                });
            }
        }
        if let Some(first_id) = this.sidebar_order.iter().find(|id| {
            this.projects.iter().any(|project| {
                project
                    .agents
                    .iter()
                    .any(|agent| agent.config.id == **id && !agent.config.archived)
            })
        }) {
            for (project_index, project) in this.projects.iter().enumerate() {
                if let Some(agent_index) = project
                    .agents
                    .iter()
                    .position(|agent| agent.config.id == *first_id)
                {
                    selected = Some(SessionLocation {
                        project_index,
                        agent_index,
                    });
                    break;
                }
            }
        }
        if let Some(session) = selected {
            this.set_view(WorkspaceView::Conversation(session), window, cx);
            if !this.deferred_connections.is_empty() {
                this.deferred_connections_deadline = Some(Instant::now() + Duration::from_secs(2));
            }
            this.conversation
                .composer
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            let view = if this
                .projects
                .iter()
                .any(|project| project.agents.iter().any(|agent| agent.config.archived))
            {
                WorkspaceView::Empty
            } else if !this.projects.is_empty() {
                WorkspaceView::NewSession {
                    step: PickerStep::Agents { project_index: 0 },
                    return_to: None,
                }
            } else {
                WorkspaceView::NewSession {
                    step: PickerStep::Folders,
                    return_to: None,
                }
            };
            this.set_view(view, window, cx);
            if matches!(this.view, WorkspaceView::NewSession { .. }) {
                this.picker
                    .input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
        }
        this.restore_panes(saved_layout, window, cx);
        this.refresh_branches(cx);
        this.pull_requests
            .schedule(&this.projects, this.active_pull_request_session(window));
        let background_executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut tick_interval = Duration::from_millis(25);
            let mut last_activity_poll = Instant::now();
            let mut last_branch_refresh = Instant::now();
            let mut fast_poll_session = None;
            let mut fast_poll_started = Instant::now();
            loop {
                background_executor.timer(tick_interval).await;
                let Ok(connecting_session) = this.update_in(cx, |this, window, cx| {
                    if last_activity_poll.elapsed() >= Duration::from_secs(1) {
                        last_activity_poll = Instant::now();
                        this.poll_activity(window, cx);
                        this.poll_open_file(window, cx);
                    }
                    this.poll_events(window, cx);
                    this.poll_sync_counts(cx);
                    this.tick_panes(window, cx);
                    #[cfg(all(
                        feature = "rio-terminal",
                        any(target_os = "linux", target_os = "macos")
                    ))]
                    this.close_exited_terminals(window, cx);
                    if last_branch_refresh.elapsed() >= Duration::from_secs(5) {
                        last_branch_refresh = Instant::now();
                        this.refresh_branches(cx);
                        this.pull_requests
                            .schedule(&this.projects, this.active_pull_request_session(window));
                    }
                    if this.pull_requests.poll() {
                        cx.notify();
                    }
                    this.view.displayed_session().and_then(|session| {
                        let agent =
                            &this.projects[session.project_index].agents[session.agent_index];
                        (agent.status == Status::Connecting).then_some(agent.config.id)
                    })
                }) else {
                    break;
                };
                if fast_poll_session != connecting_session {
                    fast_poll_session = connecting_session;
                    fast_poll_started = Instant::now();
                }
                tick_interval = if connecting_session.is_some()
                    && fast_poll_started.elapsed() < Duration::from_secs(10)
                {
                    Duration::from_millis(25)
                } else {
                    Duration::from_millis(100)
                };
            }
        })
        .detach();
        this
    }

    fn config(&self) -> Config {
        Config {
            projects: self
                .sidebar_projects()
                .into_iter()
                .map(|index| {
                    let project = &self.projects[index];
                    ProjectConfig {
                        marker: project.marker,
                        path: project.path.clone(),
                        ssh_host: project.ssh_host.clone(),
                        agents: project.agents.iter().map(AgentView::snapshot).collect(),
                    }
                })
                .collect(),
            sidebar_order: self.sidebar_order.clone(),
            nested_sidebar: self.nested_sidebar,
            sidebar_fraction: self.sidebar_fraction,
            sidebar_hidden: self.sidebar_hidden,
            font_scale: self.font_scale,
            theme: self.theme_choice,
            send_key: self.send_key,
            auto_advance: self.advance.enabled,
            key_bindings: self.key_bindings.clone(),
            reduced_motion: self.reduced_motion,
            font: self.font.clone(),
            thoughts_expanded: self.conversation.thoughts_expanded,
            tool_activity_expanded: self.conversation.tool_activity_expanded,
            diff_layout: self.diff_layout,
            notifications: self.notifications,
            claude_executable: self.claude_executable.clone(),
            agent_executables: self.agent_executables.clone(),
            saved_agents: self.saved_agents.clone(),
            last_picked_agent: self.last_picked_agent.clone(),
            web_connect_url: self.web_connect_url.clone(),
            theme_source: self.theme_source,
            pane_layout: Some(self.saved_pane_layout()),
            activity_tracking: self.activity.enabled(),
            active_time_ms: self.activity.total_ms(Instant::now()),
        }
    }

    fn persist(&mut self) {
        let config = self.config();
        self.activity.checkpoint(config.active_time_ms);
        self.persistence.submit(config);
    }

    fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    fn open_picker(&mut self, step: PickerStep, window: &mut Window, cx: &mut Context<Self>) {
        self.set_view(self.view.open_picker(step), window, cx);
        self.picker.open(step, window, cx);
        cx.notify();
    }

    fn open_change_folder(
        &mut self,
        session: SessionLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = &self.projects[session.project_index].agents[session.agent_index];
        if agent.active_work
            || agent.config.was_working
            || agent.config.active_prompt.is_some()
            || !agent.config.pending_prompts.is_empty()
        {
            self.notice = Some(Notice::Info(
                "Wait for the agent and queued prompts to finish before changing folders".into(),
            ));
            cx.notify();
            return;
        }
        self.open_picker(PickerStep::ChangeFolder { session }, window, cx);
    }

    fn back_from_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.view {
            WorkspaceView::NewSession {
                step: PickerStep::Agents { .. } | PickerStep::CloneRepository,
                ..
            } => self.open_picker(PickerStep::Folders, window, cx),
            WorkspaceView::NewSession {
                step: PickerStep::Folders | PickerStep::ChangeFolder { .. },
                return_to: Some(session),
            } => {
                self.set_view(WorkspaceView::Conversation(session), window, cx);
                self.conversation
                    .composer
                    .update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }
            _ => {}
        }
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.folder_dialog_open {
            return;
        }
        self.picker.folder_dialog_open = true;
        let pane_id = self.pane_id;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.activate_pane(pane_id, cx) {
                    return;
                }
                this.picker.folder_dialog_open = false;
                if !matches!(
                    this.view,
                    WorkspaceView::NewSession {
                        step: PickerStep::Folders | PickerStep::ChangeFolder { .. },
                        ..
                    }
                ) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.select_folder(path, window, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.notice = Some(Notice::Error(format!(
                            "Could not open folder chooser: {error}"
                        )));
                        cx.notify();
                    }
                    Err(error) => {
                        this.notice = Some(Notice::Error(format!(
                            "Folder chooser closed unexpectedly: {error}"
                        )));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn sidebar_projects(&self) -> Vec<usize> {
        let mut order = self
            .project_order
            .iter()
            .copied()
            .filter(|index| *index < self.projects.len())
            .collect::<Vec<_>>();
        for index in 0..self.projects.len() {
            if !order.contains(&index) {
                order.push(index);
            }
        }
        order
    }

    fn move_project(&mut self, dragged: usize, target: usize, cx: &mut Context<Self>) {
        let mut order = self.sidebar_projects();
        if move_sidebar_id(&mut order, dragged, target) {
            self.project_order = order;
            self.persist();
            cx.notify();
        }
    }

    fn toggle_project(&mut self, project_index: usize, cx: &mut Context<Self>) {
        if !self.collapsed_projects.insert(project_index) {
            self.collapsed_projects.remove(&project_index);
        }
        cx.notify();
    }

    fn sidebar_results(&self, query: &str) -> Vec<SessionLocation> {
        let archive_view = matches!(self.view, WorkspaceView::Archive { .. });
        self.ordered_sessions(query, archive_view)
            .into_iter()
            .filter(|location| {
                !query.is_empty()
                    || archive_view
                    || !self.sidebar_active_only
                    || self.projects[location.project_index].agents[location.agent_index]
                        .has_sidebar_status()
            })
            .collect()
    }

    /// Sessions matching `query` in the order the sidebar lists them.
    fn ordered_sessions(&self, query: &str, archive_view: bool) -> Vec<SessionLocation> {
        let mut matches = self
            .projects
            .iter()
            .enumerate()
            .flat_map(|(project_index, project)| {
                project
                    .agents
                    .iter()
                    .enumerate()
                    .filter_map(move |(agent_index, agent)| {
                        if query.is_empty() && agent.config.archived != archive_view {
                            return None;
                        }
                        let rank = session_search_score(
                            query,
                            &project.path,
                            &project.branch,
                            &agent.name,
                            agent.config.session_title(),
                        )?;
                        let order = self
                            .sidebar_order
                            .iter()
                            .position(|id| *id == agent.config.id)
                            .unwrap_or(usize::MAX);
                        Some((
                            rank,
                            order,
                            SessionLocation {
                                project_index,
                                agent_index,
                            },
                        ))
                    })
            })
            .collect::<Vec<_>>();
        let mut project_ranks = vec![0; self.projects.len()];
        for (rank, index) in self.sidebar_projects().into_iter().enumerate() {
            project_ranks[index] = rank;
        }
        matches.sort_by(|a, b| {
            (if self.nested_sidebar {
                project_ranks[a.2.project_index].cmp(&project_ranks[b.2.project_index])
            } else {
                std::cmp::Ordering::Equal
            })
            .then_with(|| {
                if query.is_empty() {
                    a.1.cmp(&b.1)
                } else {
                    b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1))
                }
            })
        });
        matches
            .into_iter()
            .map(|(_, _, location)| location)
            .collect()
    }

    fn confirm_sidebar_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(location) = self.highlighted_sidebar_result(cx) else {
            return;
        };
        if self.projects[location.project_index].agents[location.agent_index]
            .config
            .archived
        {
            self.set_archived(
                location.project_index,
                location.agent_index,
                false,
                window,
                cx,
            );
        } else {
            self.show_session(location, window, cx);
        }
    }

    fn highlighted_sidebar_result(&self, cx: &App) -> Option<SessionLocation> {
        let query = self.sidebar_search.read(cx).value();
        self.sidebar_results(query.trim())
            .get(self.sidebar_selection)
            .copied()
    }

    fn terminal_picker_available(&self, cx: &Context<Self>) -> bool {
        cfg!(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        )) && matches!(self.view, WorkspaceView::NewSession {
                step: PickerStep::Agents { project_index }, ..
            } if self.projects[project_index].ssh_host.is_none())
            && score(self.picker.input.read(cx).value().trim(), "Terminal").is_some()
    }

    fn agent_results(&self, cx: &Context<Self>) -> Vec<AgentChoice> {
        let query = self.picker.input.read(cx).value();
        let query = query.trim();
        let mut agents = self
            .picker
            .available_agents
            .iter()
            .filter_map(|agent| {
                let rank = if query.is_empty() {
                    i32::from(self.last_picked_agent.as_ref().is_some_and(|last| {
                        last.name == agent.name && last.command == agent.command
                    }))
                } else {
                    score(query, &agent.name)
                        .map(|rank| rank + 30)
                        .or_else(|| score(query, &agent.command.join(" ")))?
                };
                Some((rank, agent.clone()))
            })
            .collect::<Vec<_>>();
        agents.sort_by(|(a_rank, a), (b_rank, b)| {
            b_rank.cmp(a_rank).then_with(|| a.name.cmp(&b.name))
        });
        agents.into_iter().map(|(_, agent)| agent).collect()
    }

    fn select_folder(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let WorkspaceView::NewSession {
            step: PickerStep::ChangeFolder { session },
            ..
        } = self.view
        {
            let agent = &self.projects[session.project_index].agents[session.agent_index];
            if agent.active_work
                || agent.config.was_working
                || agent.config.active_prompt.is_some()
                || !agent.config.pending_prompts.is_empty()
            {
                self.notice = Some(Notice::Info(
                    "Wait for the agent and queued prompts to finish before changing folders"
                        .into(),
                ));
                cx.notify();
                return;
            }
        }
        let (path, ssh_host) = match crate::remote::parse_project(&path.to_string_lossy()) {
            Ok(Some(remote)) => (remote.path, Some(remote.host)),
            Ok(None) => match path.canonicalize() {
                Ok(path) if path.is_dir() => (path, None),
                _ => {
                    self.notice = Some(Notice::Error("Choose an existing folder".into()));
                    cx.notify();
                    return;
                }
            },
            Err(error) => {
                self.notice = Some(Notice::Error(error));
                cx.notify();
                return;
            }
        };
        let project_index = self.ensure_project(path, ssh_host);
        self.notice = None;
        if let WorkspaceView::NewSession {
            step: PickerStep::ChangeFolder { session },
            ..
        } = self.view
        {
            self.move_session_to_project(session, project_index, window, cx);
        } else {
            self.open_picker(PickerStep::Agents { project_index }, window, cx);
        }
    }

    fn ensure_project(&mut self, path: PathBuf, ssh_host: Option<String>) -> usize {
        if let Some(index) = self
            .projects
            .iter()
            .position(|project| project.path == path && project.ssh_host == ssh_host)
        {
            index
        } else {
            self.projects.push(ProjectView {
                marker: MarkerOverrides::default(),
                branch: ssh_host.clone().unwrap_or_else(|| branch(&path)),
                sync_counts: None,
                path: path.clone(),
                ssh_host: ssh_host.clone(),
                agents: Vec::new(),
            });
            self.picker.folder_search.add_recent(match &ssh_host {
                Some(host) => PathBuf::from(crate::remote::project_label(host, &path)),
                None => path,
            });
            self.persist();
            self.projects.len() - 1
        }
    }

    fn start_picked_agent(
        &mut self,
        project_index: usize,
        agent: &AgentChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_picked_agent = Some(SavedAgent {
            name: agent.name.clone(),
            command: agent.command.clone(),
        });
        self.start_agent_for_project(
            project_index,
            agent.command.clone(),
            Some(agent.name.clone()),
            window,
            cx,
        );
    }

    fn start_agent_for_project(
        &mut self,
        project_index: usize,
        command: Vec<String>,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let (id, agent_index) = self.create_agent_for_project(project_index, command, name, cx);
        self.set_view(
            WorkspaceView::Conversation(SessionLocation {
                project_index,
                agent_index,
            }),
            window,
            cx,
        );
        self.conversation
            .composer
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
        id
    }

    fn create_agent_for_project(
        &mut self,
        project_index: usize,
        command: Vec<String>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> (u64, usize) {
        self.create_session_for_project(project_index, command, name, false, cx)
    }

    fn create_session_for_project(
        &mut self,
        project_index: usize,
        command: Vec<String>,
        name: Option<String>,
        terminal: bool,
        cx: &mut Context<Self>,
    ) -> (u64, usize) {
        let id = self.next_agent_id;
        let config = AgentConfig {
            id,
            terminal,
            command,
            archived: false,
            display_name: name,
            title: None,
            custom_title: None,
            session_id: None,
            model: None,
            context: None,
            pull_requests: Vec::new(),
            messages: Vec::new(),
            available_commands: Vec::new(),
            pending_prompts: Vec::new(),
            active_prompt: None,
            prompt_history: Vec::new(),
            was_working: false,
            session_has_activity: false,
            fork_pending: false,
            fork_source: None,
        };
        self.sidebar_order.push(config.id);
        self.next_agent_id += 1;
        let agent_index = self.projects[project_index].agents.len();
        self.projects[project_index]
            .agents
            .push(AgentView::new(config, self.images.clone()));
        self.connect(project_index, agent_index);
        if !self.deferred_connections.is_empty() {
            self.deferred_connections_deadline = Some(Instant::now() + Duration::from_secs(2));
        }
        self.notice = None;
        self.persist();
        cx.notify();
        (id, agent_index)
    }

    fn move_agent(&mut self, dragged: u64, target: u64, cx: &mut Context<Self>) {
        if self.nested_sidebar
            && self
                .agent_location(dragged)
                .map(|location| location.project_index)
                != self
                    .agent_location(target)
                    .map(|location| location.project_index)
        {
            return;
        }
        if move_sidebar_id(&mut self.sidebar_order, dragged, target) {
            self.persist();
            cx.notify();
        }
    }

    fn archive_project(
        &mut self,
        project_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Archive the displayed session last so its replacement is outside this project.
        let current = self
            .view
            .return_to()
            .filter(|session| session.project_index == project_index);
        for agent_index in 0..self.projects[project_index].agents.len() {
            if current.is_some_and(|session| session.agent_index == agent_index) {
                continue;
            }
            self.set_archived(project_index, agent_index, true, window, cx);
        }
        if let Some(session) = current {
            self.set_archived(project_index, session.agent_index, true, window, cx);
        }
    }

    fn set_archived(
        &mut self,
        project_index: usize,
        agent_index: usize,
        archived: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = &mut self.projects[project_index].agents[agent_index];
        if agent.config.archived == archived {
            return;
        }
        if archived {
            let agent_id = agent.config.id;
            agent.controller.archive();
            agent.elicitations.clear();
            self.pending_completions.remove(&agent_id);
            self.advance.forget(agent_id);
            self.check_advance_wait(cx);
            self.deferred_connections.retain(|id| *id != agent_id);
            #[cfg(all(
                feature = "rio-terminal",
                any(target_os = "linux", target_os = "macos")
            ))]
            self.terminals.remove(&agent_id);
            #[cfg(target_os = "linux")]
            self.notification_service.dismiss(&agent_id.to_string());
            let location = SessionLocation {
                project_index,
                agent_index,
            };
            if self.view.return_to() == Some(location) {
                let next = self.sidebar_order.iter().find_map(|id| {
                    self.projects.iter().enumerate().find_map(|(pi, project)| {
                        project.agents.iter().enumerate().find_map(|(ai, agent)| {
                            (agent.config.id == *id && !agent.config.archived).then_some(
                                SessionLocation {
                                    project_index: pi,
                                    agent_index: ai,
                                },
                            )
                        })
                    })
                });
                self.set_view(self.view.session_archived(location, next), window, cx);
            }
        } else {
            self.reopen_session(project_index, agent_index);
            self.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index,
                    agent_index,
                }),
                window,
                cx,
            );
            self.conversation
                .composer
                .update(cx, |input, cx| input.focus(window, cx));
        }
        self.persist();
        cx.notify();
    }

    fn reopen_session(&mut self, project_index: usize, agent_index: usize) {
        let agent = &mut self.projects[project_index].agents[agent_index];
        agent.config.archived = false;
        if agent.connection.is_none() {
            self.connect(project_index, agent_index);
        }
    }

    fn confirm_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.view {
            WorkspaceView::NewSession {
                step: PickerStep::CloneRepository,
                ..
            } => self.start_clone(cx),
            WorkspaceView::NewSession {
                step: PickerStep::Folders | PickerStep::ChangeFolder { .. },
                ..
            } => {
                if let Some(path) = self
                    .picker
                    .folder_search
                    .results()
                    .get(self.picker.selection)
                    .cloned()
                {
                    self.select_folder(path, window, cx);
                } else {
                    self.notice = Some(Notice::Error(
                        "Enter a local absolute path or ssh://host/absolute/path.".into(),
                    ));
                    cx.notify();
                }
            }
            WorkspaceView::NewSession {
                step: PickerStep::Agents { project_index },
                ..
            } => {
                let agents = self.agent_results(cx);
                if let Some(agent) = agents.get(self.picker.selection) {
                    self.start_picked_agent(project_index, agent, window, cx);
                } else if self.terminal_picker_available(cx)
                    && self.picker.selection == agents.len()
                {
                    #[cfg(all(
                        feature = "rio-terminal",
                        any(target_os = "linux", target_os = "macos")
                    ))]
                    self.start_project_terminal(window, cx);
                } else {
                    self.start_custom_agent(project_index, window, cx);
                }
            }
            _ => {}
        }
    }

    fn start_custom_agent(
        &mut self,
        project_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.picker.input.read(cx).value().to_string();
        match shell_words::split(value.trim()) {
            Ok(command) if !command.is_empty() => {
                self.start_agent_for_project(project_index, command, None, window, cx);
            }
            _ => {
                self.notice = Some(Notice::Error(
                    "Enter an ACP executable and its arguments".into(),
                ));
                cx.notify();
            }
        }
    }

    fn quick_open(&mut self, _: &QuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picker(PickerStep::Folders, window, cx);
    }

    /// Starts another session with the displayed session's agent and
    /// project, or opens the folder picker when no session is displayed.
    fn new_session(&mut self, _: &NewSession, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.close_settings(window, cx);
        }
        let Some(SessionLocation {
            project_index,
            agent_index,
        }) = self.view.return_to()
        else {
            self.open_picker(PickerStep::Folders, window, cx);
            return;
        };
        let agent = &self.projects[project_index].agents[agent_index];
        let command = agent.config.command.clone();
        let name = agent.config.display_name.clone();
        self.start_agent_for_project(project_index, command, name, window, cx);
    }

    fn open_settings_action(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.is_none() {
            self.open_settings(window, cx);
        }
    }

    fn archive_session(&mut self, _: &ArchiveSession, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        ))]
        if self.terminal_focused(window, cx) {
            cx.propagate();
            return;
        }
        if self.settings.is_some() {
            return;
        }
        self.activate_keyboard_pane(window, cx);
        if let Some(session) = self.view.displayed_session() {
            self.set_archived(session.project_index, session.agent_index, true, window, cx);
        }
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_hidden = !self.sidebar_hidden;
        if self.sidebar_hidden
            && self
                .sidebar_search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.conversation
                .composer
                .update(cx, |input, cx| input.focus(window, cx));
        }
        self.persist();
        cx.notify();
    }

    fn toggle_diff(&mut self, _: &ToggleDiff, _: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return;
        }
        let Some(session) = self.view.displayed_session() else {
            return;
        };
        if self.diff.visible && self.file_preview.is_none() {
            self.close_diff();
            cx.notify();
        } else {
            self.open_diff(session.project_index, cx);
        }
    }

    fn search_sessions(&mut self, _: &SearchSessions, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.close_settings(window, cx);
        }
        self.activate_keyboard_pane(window, cx);
        self.sidebar_hidden = false;
        self.sidebar_search
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn next_session(&mut self, _: &NextSession, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_session(true, window, cx);
    }

    fn previous_session(
        &mut self,
        _: &PreviousSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_session(false, window, cx);
    }

    fn activate_session_slot(
        &mut self,
        action: &ActivateSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(&location) = self.ordered_sessions("", false).get(action.0) {
            self.show_session(location, window, cx);
        }
    }

    fn focus_session_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.view.displayed_session() {
            let config = &self.projects[session.project_index].agents[session.agent_index].config;
            if config.terminal {
                #[cfg(all(
                    feature = "rio-terminal",
                    any(target_os = "linux", target_os = "macos")
                ))]
                if self.focus_terminal(config.id, window, cx) {
                    return;
                }
                self.pane_focus.focus(window, cx);
                return;
            }
        }
        self.conversation
            .composer
            .update(cx, |input, cx| input.focus(window, cx));
    }

    fn show_session(
        &mut self,
        location: SessionLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.is_some() {
            self.close_settings(window, cx);
        }
        self.set_view(WorkspaceView::Conversation(location), window, cx);
        self.focus_session_input(window, cx);
        cx.notify();
    }

    /// Moves to the adjacent active session in sidebar order, wrapping at
    /// either end.
    fn cycle_session(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sessions = self.ordered_sessions("", false);
        if sessions.is_empty() {
            return;
        }
        let count = sessions.len();
        let current = self
            .view
            .return_to()
            .and_then(|location| sessions.iter().position(|other| *other == location));
        let next = match (current, forward) {
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        self.show_session(sessions[next], window, cx);
    }

    fn zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        self.set_font_scale(self.font_scale + FONT_SCALE_STEP, cx);
        self.sync_settings_text_size(window, cx);
    }

    fn zoom_out(&mut self, _: &ZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        self.set_font_scale(self.font_scale - FONT_SCALE_STEP, cx);
        self.sync_settings_text_size(window, cx);
    }

    fn zoom_reset(&mut self, _: &ZoomReset, window: &mut Window, cx: &mut Context<Self>) {
        self.set_font_scale(1.0, cx);
        self.sync_settings_text_size(window, cx);
    }

    pub(super) fn select_theme(
        &mut self,
        choice: crate::appearance::Choice,
        cx: &mut Context<Self>,
    ) {
        match crate::appearance::select(choice, self.font_scale, cx) {
            Ok(()) => {
                self.theme_choice = choice;
                // Font and background changes can alter Markdown layout.
                let scroll_top = self.conversation.chat_list.logical_scroll_top();
                self.conversation
                    .chat_list
                    .reset(self.conversation.chat_rows.len());
                self.conversation.chat_list.scroll_to(scroll_top);
                self.persist();
            }
            Err(error) => {
                self.notice = Some(Notice::Error(format!("Could not apply theme: {error:#}")))
            }
        }
        cx.notify();
    }

    fn set_font_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = ((scale * 10.).round() / 10.).clamp(MIN_FONT_SCALE, MAX_FONT_SCALE);
        if scale == self.font_scale {
            return;
        }
        self.font_scale = scale;
        crate::appearance::set_scale(scale, cx);
        let acknowledgement = format!("Zoom {:.0}%", scale * 100.);
        self.notice = Some(Notice::Info(acknowledgement.clone()));
        self.persist();
        // Theme::update also refreshes every window, so the next frame lays
        // text out at the new sizes.
        Theme::update(cx, |theme| set_theme_font_scale(theme, scale));
        self.conversation.resize_composers(self.font_scale, cx);
        self.zoom_notice_generation += 1;
        let generation = self.zoom_notice_generation;
        if self.notice.as_ref().map(Notice::message) == Some(acknowledgement.as_str()) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ZOOM_NOTICE_TIMEOUT).await;
                this.update(cx, |this, cx| {
                    if this.zoom_notice_generation == generation
                        && this.notice.as_ref().map(Notice::message)
                            == Some(acknowledgement.as_str())
                    {
                        this.notice = None;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    fn workspace_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace_key_down_with_key(event, None, window, cx);
    }

    fn workspace_key_down_with_key(
        &mut self,
        event: &KeyDownEvent,
        logical_key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_editor_focused(window, cx) {
            return;
        }
        self.activate_keyboard_pane(window, cx);
        if !self.shortcut_customized(Shortcut::Send)
            && self.send_key == SendKey::AltEnter
            && is_alt_enter(&event.keystroke)
            && self.composer_focused(window, cx)
        {
            cx.stop_propagation();
            self.send_prompt(window, cx);
            return;
        }
        if self
            .sidebar_search
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            if logical_key.is_none() && is_alt_enter(&event.keystroke) {
                cx.stop_propagation();
                if let Some(location) = self.highlighted_sidebar_result(cx) {
                    let target = self
                        .sidebar_search_origin
                        .unwrap_or(self.pane_layout.focused);
                    self.open_session_to_side(location, target, window, cx);
                }
                return;
            }
            let value = self.sidebar_search.read(cx).value().to_string();
            match logical_key.unwrap_or_else(|| self.navigation_key(&event.keystroke.key)) {
                "escape" => {
                    if value.is_empty() {
                        if let Some(origin) = self.sidebar_search_origin {
                            self.activate_pane(origin, cx);
                        }
                        match self.view {
                            WorkspaceView::NewSession {
                                step: PickerStep::CloneRepository,
                                ..
                            } => {
                                self.picker
                                    .clone
                                    .name
                                    .update(cx, |input, cx| input.focus(window, cx));
                            }
                            WorkspaceView::NewSession { .. } => {
                                self.picker
                                    .input
                                    .update(cx, |input, cx| input.focus(window, cx));
                            }
                            WorkspaceView::Empty | WorkspaceView::Archive { return_to: None } => {
                                self.pane_focus.focus(window, cx);
                            }
                            _ => self.focus_session_input(window, cx),
                        }
                    } else {
                        self.sidebar_search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    cx.stop_propagation();
                }
                key @ ("up" | "down") => {
                    let count = self.sidebar_results(value.trim()).len();
                    if count > 0 {
                        let step = if key == "down" { 1 } else { count - 1 };
                        self.sidebar_selection = (self.sidebar_selection + step) % count;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }
        let WorkspaceView::NewSession { step, .. } = self.view else {
            return;
        };
        if matches!(step, PickerStep::CloneRepository) {
            if logical_key.unwrap_or_else(|| self.navigation_key(&event.keystroke.key)) == "escape"
            {
                self.back_from_picker(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let count = match step {
            PickerStep::CloneRepository => 0,
            PickerStep::Folders | PickerStep::ChangeFolder { .. } => {
                self.picker.folder_search.results().len()
            }
            PickerStep::Agents { .. } => {
                self.agent_results(cx).len()
                    + usize::from(self.terminal_picker_available(cx))
                    + usize::from(!self.picker.input.read(cx).value().trim().is_empty())
            }
        };
        match logical_key.unwrap_or_else(|| self.navigation_key(&event.keystroke.key)) {
            "down" if count > 0 => {
                self.picker.selection = (self.picker.selection + 1) % count;
                cx.stop_propagation();
                cx.notify();
            }
            "up" if count > 0 => {
                self.picker.selection = (self.picker.selection + count - 1) % count;
                cx.stop_propagation();
                cx.notify();
            }
            "escape" => {
                if self.picker.input.read(cx).value().is_empty() {
                    self.back_from_picker(window, cx);
                } else {
                    self.picker
                        .input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn slash_results(&self, cx: &Context<Self>) -> Vec<SlashCommand> {
        if self.conversation.slash_dismissed {
            return Vec::new();
        }
        let Some(SessionLocation {
            project_index,
            agent_index,
        }) = self.view.displayed_session()
        else {
            return Vec::new();
        };
        let draft = self.conversation.composer.read(cx).value().to_string();
        matching_slash_commands(
            &self.projects[project_index].agents[agent_index]
                .config
                .available_commands,
            &draft,
        )
    }

    fn update_file_query(&mut self, cx: &Context<Self>) {
        let input = self.conversation.composer.read(cx);
        let draft = input.value().to_string();
        let query = file_mention(&draft, input.cursor_position()).map(|(_, query)| query);
        if let (Some(search), Some(query)) = (self.conversation.file_search.as_mut(), query) {
            search.set_query(query);
        }
    }

    fn file_results(&self, cx: &Context<Self>) -> Vec<String> {
        if self.conversation.file_dismissed || self.view.displayed_session().is_none() {
            return Vec::new();
        }
        let input = self.conversation.composer.read(cx);
        let draft = input.value().to_string();
        let Some((_, query)) = file_mention(&draft, input.cursor_position()) else {
            return Vec::new();
        };
        self.conversation
            .file_search
            .as_ref()
            .filter(|search| search.query() == query)
            .map_or_else(Vec::new, |search| search.results().to_vec())
    }

    fn file_mention_active(&self, cx: &Context<Self>) -> bool {
        if self.conversation.file_dismissed || self.view.displayed_session().is_none() {
            return false;
        }
        let input = self.conversation.composer.read(cx);
        file_mention(&input.value(), input.cursor_position()).is_some()
    }

    fn complete_file(&mut self, file: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.conversation.composer.read(cx);
        let draft = input.value().to_string();
        let Some((range, _)) = file_mention(&draft, input.cursor_position()) else {
            return;
        };
        let (value, cursor) = completed_file_text(&draft, range, file);
        self.conversation.composer.update(cx, |input, cx| {
            input.replace_all(value, window, cx);
            input.set_cursor_position(cursor, window, cx);
        });
        self.conversation.file_dismissed = true;
        cx.notify();
    }

    fn complete_slash_command(
        &mut self,
        command: SlashCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = completed_slash_text(&command);
        let column = value.encode_utf16().count() as u32;
        self.conversation.composer.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.set_cursor_position(Position::new(0, column), window, cx);
        });
        self.conversation.slash_selection = 0;
        self.conversation.slash_dismissed = true;
        cx.notify();
    }

    fn composer_focused(&self, window: &Window, cx: &App) -> bool {
        self.conversation
            .composer
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    }

    fn handle_slash_action(
        &mut self,
        action: SlashAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_keyboard_pane(window, cx);
        if !self.composer_focused(window, cx) {
            return;
        }
        let files = self.file_results(cx);
        if !files.is_empty() {
            match action {
                SlashAction::Down => {
                    self.conversation.file_selection =
                        (self.conversation.file_selection + 1) % files.len()
                }
                SlashAction::Up => {
                    self.conversation.file_selection =
                        (self.conversation.file_selection + files.len() - 1) % files.len()
                }
                SlashAction::Complete => {
                    let index = self.conversation.file_selection.min(files.len() - 1);
                    self.complete_file(&files[index], window, cx);
                }
                SlashAction::Dismiss => self.conversation.file_dismissed = true,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.file_mention_active(cx)
            && matches!(
                action,
                SlashAction::Up | SlashAction::Down | SlashAction::Dismiss
            )
        {
            if matches!(action, SlashAction::Dismiss) {
                self.conversation.file_dismissed = true;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        let commands = self.slash_results(cx);
        if commands.is_empty() {
            if matches!(action, SlashAction::Up | SlashAction::Down) {
                self.handle_prompt_recall(matches!(action, SlashAction::Up), window, cx);
            }
            return;
        }
        match action {
            SlashAction::Down => {
                self.conversation.slash_selection =
                    (self.conversation.slash_selection + 1) % commands.len();
            }
            SlashAction::Up => {
                self.conversation.slash_selection =
                    (self.conversation.slash_selection + commands.len() - 1) % commands.len();
            }
            SlashAction::Complete => {
                let index = self.conversation.slash_selection.min(commands.len() - 1);
                self.complete_slash_command(commands[index].clone(), window, cx);
            }
            SlashAction::Dismiss => {
                self.conversation.slash_dismissed = true;
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_editor_focused(window, cx) {
            return;
        }
        #[cfg(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        ))]
        if self.terminal_focused(window, cx) {
            return;
        }
        if self.settings.is_some() {
            return;
        }
        self.activate_keyboard_pane(window, cx);
        if self.conversation.renaming.is_some() {
            self.finish_rename_session(false, cx);
            self.conversation
                .composer
                .update(cx, |input, cx| input.focus(window, cx));
            cx.stop_propagation();
            return;
        }
        if self.mobile_access.provider_prompt.take().is_some() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.mobile_access.pairing_visible {
            self.mobile_access.pairing_visible = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.file_mention_active(cx) {
            self.handle_slash_action(SlashAction::Dismiss, window, cx);
            return;
        }
        if !matches!(self.view, WorkspaceView::NewSession { .. })
            && let Some(SessionLocation {
                project_index,
                agent_index,
            }) = self.view.displayed_session()
        {
            let agent = &self.projects[project_index].agents[agent_index];
            if agent.active_work && !agent.cancel_requested {
                self.cancel_prompt(cx);
                cx.stop_propagation();
                return;
            }
        }
        self.handle_slash_action(SlashAction::Dismiss, window, cx);
    }

    fn handle_prompt_recall(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.view.displayed_session() else {
            return;
        };
        let input = self.conversation.composer.read(cx);
        let current = input.value().to_string();
        let line = input.cursor_position().line as usize;
        if (up && line != 0) || (!up && line < current.matches('\n').count()) {
            return;
        }
        let agent = &self.projects[session.project_index].agents[session.agent_index];
        if up
            && !self.composer_has_draft(agent.config.id, cx)
            && let Some(index) = agent.config.pending_prompts.len().checked_sub(1)
        {
            let agent_id = agent.config.id;
            let prompt = agent.config.pending_prompts[index].clone();
            self.edit_queued_prompt(agent_id, index, &prompt, window, cx);
            cx.stop_propagation();
            return;
        }
        let Some(value) = PromptRecall::step(
            &mut self.conversation.prompt_recall,
            agent.config.id,
            &agent.config.prompt_history,
            &current,
            up,
        ) else {
            return;
        };
        let line = value.matches('\n').count() as u32;
        let column = value
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .encode_utf16()
            .count() as u32;
        self.conversation.composer.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.set_cursor_position(Position::new(line, column), window, cx);
        });
        cx.stop_propagation();
        cx.notify();
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.save_on_exit();
    }
}

/// Shows the session at this zero-based position in the sidebar.
#[derive(gpui_kit::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = workspace, no_json)]
struct ActivateSession(usize);

const SESSION_SLOTS: usize = 9;

fn key_bindings() -> Vec<KeyBinding> {
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let session_slots = (0..SESSION_SLOTS).map(|slot| {
        KeyBinding::new(
            &format!("{primary}-{}", slot + 1),
            ActivateSession(slot),
            None,
        )
    });
    let mut bindings = if cfg!(target_os = "macos") {
        vec![
            KeyBinding::new("cmd-n", NewSession, None),
            KeyBinding::new("cmd-shift-n", QuickOpen, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-shift-d", ToggleDiff, None),
            KeyBinding::new("cmd-k", SearchSessions, None),
            KeyBinding::new("cmd-}", NextSession, None),
            KeyBinding::new("cmd-{", PreviousSession, None),
            KeyBinding::new("ctrl-tab", NextSession, None),
            KeyBinding::new("ctrl-shift-tab", PreviousSession, None),
            KeyBinding::new("cmd-=", ZoomIn, None),
            KeyBinding::new("cmd-+", ZoomIn, None),
            KeyBinding::new("cmd--", ZoomOut, None),
            KeyBinding::new("cmd-0", ZoomReset, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("cmd-alt-h", HideOthers, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]
    } else {
        vec![
            KeyBinding::new("ctrl-n", NewSession, None),
            KeyBinding::new("ctrl-shift-n", QuickOpen, None),
            KeyBinding::new("ctrl-,", OpenSettings, None),
            KeyBinding::new("ctrl-b", ToggleSidebar, None),
            KeyBinding::new("ctrl-shift-d", ToggleDiff, None),
            KeyBinding::new("ctrl-k", SearchSessions, None),
            KeyBinding::new("ctrl-tab", NextSession, None),
            KeyBinding::new("ctrl-shift-tab", PreviousSession, None),
            KeyBinding::new("ctrl-pagedown", NextSession, None),
            KeyBinding::new("ctrl-pageup", PreviousSession, None),
            KeyBinding::new("ctrl-=", ZoomIn, None),
            KeyBinding::new("ctrl-+", ZoomIn, None),
            KeyBinding::new("ctrl--", ZoomOut, None),
            KeyBinding::new("ctrl-0", ZoomReset, None),
        ]
    };
    bindings.extend([
        KeyBinding::new("ctrl-t", NewSession, None),
        KeyBinding::new("ctrl-w", ArchiveSession, None),
    ]);
    bindings.extend(session_slots);
    bindings
}

pub(crate) fn run(requests: Option<async_channel::Receiver<crate::desktop_control::Request>>) {
    tray::application()
        .with_assets(AppAssets)
        .run(move |cx: &mut App| {
            cx.set_app_identity(APP_IDENTIFIER, "Agentaps");
            gpui_kit::init(cx);
            cx.bind_keys([KeyBinding::new(
                "ctrl-enter",
                gpui_kit::component::input::Enter {
                    secondary: true,
                    shift: true,
                },
                Some("Input"),
            )]);
            cx.bind_keys(key_bindings());
            #[cfg(target_os = "macos")]
            {
                use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
                use gpui_kit::{Menu, MenuItem, OsAction};
                cx.on_action(|_: &Hide, cx| cx.hide());
                cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
                cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
                cx.set_menus(vec![
                    Menu::new("Agentaps").items([
                        MenuItem::action("Settings…", OpenSettings),
                        MenuItem::separator(),
                        MenuItem::action("Hide Agentaps", Hide),
                        MenuItem::action("Hide Others", HideOthers),
                        MenuItem::action("Show All", ShowAll),
                        MenuItem::separator(),
                        MenuItem::action("Quit Agentaps", Quit),
                    ]),
                    Menu::new("File").items([
                        MenuItem::action("New Session", NewSession),
                        MenuItem::action("New Session in Folder…", QuickOpen),
                    ]),
                    Menu::new("Edit").items([
                        MenuItem::os_action("Undo", Undo, OsAction::Undo),
                        MenuItem::os_action("Redo", Redo, OsAction::Redo),
                        MenuItem::separator(),
                        MenuItem::os_action("Cut", Cut, OsAction::Cut),
                        MenuItem::os_action("Copy", Copy, OsAction::Copy),
                        MenuItem::os_action("Paste", Paste, OsAction::Paste),
                        MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
                    ]),
                    Menu::new("View").items([
                        MenuItem::action("Toggle Sidebar", ToggleSidebar),
                        MenuItem::action("Toggle Diff", ToggleDiff),
                        MenuItem::action("Search Sessions", SearchSessions),
                        MenuItem::separator(),
                        MenuItem::action("Zoom In", ZoomIn),
                        MenuItem::action("Zoom Out", ZoomOut),
                        MenuItem::separator(),
                        MenuItem::action("Reset Zoom", ZoomReset),
                    ]),
                    Menu::new("Window").items([
                        MenuItem::action("Minimize", Minimize),
                        MenuItem::action("Zoom", ZoomWindow),
                        MenuItem::separator(),
                        MenuItem::action("Next Session", NextSession),
                        MenuItem::action("Previous Session", PreviousSession),
                    ]),
                ]);
            }
            if let Ok((config, _)) = config::load() {
                crate::theming::set_source(config.theme_source, cx);
            }
            crate::theming::initialize(cx);
            crate::appearance::initialize(cx);
            let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
            let window_handle = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    window.set_window_title("Agentaps");
                    #[cfg(target_os = "macos")]
                    window.on_window_should_close(cx, |_, cx| {
                        cx.defer(|cx| cx.hide());
                        false
                    });
                    let workspace = cx.new(|cx| Workspace::new(window, cx));
                    #[cfg(not(target_os = "macos"))]
                    {
                        let view = workspace.downgrade();
                        window.on_window_should_close(cx, move |window, cx| {
                            view.update(cx, |this, cx| this.should_close_window(window, cx))
                                .unwrap_or(true)
                        });
                    }
                    workspace
                },
            )
            .expect("Could not open GPUI window");
            // App-level handlers so menu items and shortcuts reach the
            // workspace regardless of which element holds focus.
            let (window_handle, workspace) = window_handle;
            tray::initialize(window_handle, &workspace, requests, cx);
            fn on_workspace_action<A: gpui_kit::Action>(
                window_handle: gpui_kit::AnyWindowHandle,
                workspace: Entity<Workspace>,
                handler: fn(&mut Workspace, &A, &mut Window, &mut Context<Workspace>),
                cx: &mut App,
            ) {
                cx.on_action(move |action: &A, cx| {
                    let workspace = workspace.clone();
                    window_handle
                        .update(cx, |_, window, cx| {
                            workspace.update(cx, |this, cx| handler(this, action, window, cx))
                        })
                        .ok();
                });
            }
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::quit_with_file,
                cx,
            );
            on_workspace_action(window_handle, workspace.clone(), Workspace::quick_open, cx);
            on_workspace_action(window_handle, workspace.clone(), Workspace::new_session, cx);
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::archive_session,
                cx,
            );
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::open_settings_action,
                cx,
            );
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::toggle_sidebar,
                cx,
            );
            on_workspace_action(window_handle, workspace.clone(), Workspace::toggle_diff, cx);
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::search_sessions,
                cx,
            );
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::next_session,
                cx,
            );
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::previous_session,
                cx,
            );
            on_workspace_action(
                window_handle,
                workspace.clone(),
                Workspace::activate_session_slot,
                cx,
            );
            on_workspace_action(window_handle, workspace.clone(), Workspace::zoom_in, cx);
            on_workspace_action(window_handle, workspace.clone(), Workspace::zoom_out, cx);
            on_workspace_action(window_handle, workspace, Workspace::zoom_reset, cx);
            cx.on_action(move |_: &Minimize, cx| {
                window_handle
                    .update(cx, |_, window, _| window.minimize_window())
                    .ok();
            });
            cx.on_action(move |_: &ZoomWindow, cx| {
                window_handle
                    .update(cx, |_, window, _| window.zoom_window())
                    .ok();
            });
            cx.activate(true);
        });
}
