//! UI components own their related state rather than sharing flat workspace fields.
use super::*;

/// Checkout totals remain available to every visible pane, independently of
/// the shared review panel and its focused checkout.
pub(super) struct PaneDiffCounts {
    pub(super) counts: HashMap<PathBuf, (usize, usize)>,
    pending: HashSet<PathBuf>,
    refreshed: HashMap<PathBuf, Instant>,
    tx: Sender<(PathBuf, Option<(usize, usize)>)>,
    rx: Receiver<(PathBuf, Option<(usize, usize)>)>,
}

impl Default for PaneDiffCounts {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            counts: HashMap::new(),
            pending: HashSet::new(),
            refreshed: HashMap::new(),
            tx,
            rx,
        }
    }
}

impl PaneDiffCounts {
    pub(super) fn remember(&mut self, path: PathBuf, counts: Option<(usize, usize)>) {
        self.counts.insert(path.clone(), counts.unwrap_or_default());
        self.refreshed.insert(path, Instant::now());
    }

    pub(super) fn poll(&mut self, paths: HashSet<PathBuf>, watched_path: Option<&Path>) -> bool {
        let mut changed = false;
        while let Ok((path, counts)) = self.rx.try_recv() {
            self.pending.remove(&path);
            self.refreshed.insert(path.clone(), Instant::now());
            if let Some(counts) = counts {
                changed |= self.counts.insert(path, counts) != Some(counts);
            } else {
                changed |= self.counts.remove(&path).is_some();
            }
        }
        self.counts.retain(|path, _| paths.contains(path));
        self.refreshed.retain(|path, _| paths.contains(path));
        for path in paths {
            // The active checkout already has a watcher and a load in flight.
            if watched_path == Some(path.as_path())
                || self.pending.contains(&path)
                || self
                    .refreshed
                    .get(&path)
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
            {
                continue;
            }
            self.pending.insert(path.clone());
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let counts = crate::git_diff::line_counts(&path).ok().flatten();
                let _ = tx.send((path, counts));
            });
        }
        changed
    }
}

pub(super) struct DiffState {
    pub(super) pane_counts: PaneDiffCounts,
    pub(super) visible: bool,
    pub(super) comments: HashMap<u64, Vec<super::diff_review::DiffComment>>,
    pub(super) presentation: DiffPresentation,
    pub(super) viewer: Entity<gpui_kit::component::diff::DiffState>,
    pub(super) tx: Sender<(u64, DiffLoadResult)>,
    pub(super) rx: Receiver<(u64, DiffLoadResult)>,
    pub(super) request_id: u64,
    pub(super) watch_tx: Sender<crate::diff_watch::Change>,
    pub(super) watch_rx: Receiver<crate::diff_watch::Change>,
    pub(super) watcher_tx: Sender<(u64, notify::Result<notify::RecommendedWatcher>)>,
    pub(super) watcher_rx: Receiver<(u64, notify::Result<notify::RecommendedWatcher>)>,
    pub(super) watch_generation: u64,
    pub(super) watched_project: Option<usize>,
    pub(super) watcher: Option<notify::RecommendedWatcher>,
    pub(super) refresh_due: Option<Instant>,
    pub(super) first_change_at: Option<Instant>,
    pub(super) poll_at: Option<Instant>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
    pub(super) counts: Option<(usize, usize)>,
    pub(super) files: Vec<DiffFile>,
    pub(super) file_stats: Vec<(usize, usize)>,
}

pub(super) struct SyncState {
    pub(super) tx: Sender<SyncUpdate>,
    pub(super) rx: Receiver<SyncUpdate>,
    pub(super) loading: bool,
    pub(super) in_progress: HashSet<(PathBuf, Option<String>)>,
    pub(super) refresh_pending: HashSet<(PathBuf, Option<String>)>,
    pub(super) last_remote_sync: Instant,
    pub(super) last_upstream_fetch: Instant,
}

pub(super) struct PickerState {
    #[cfg(all(target_os = "linux", feature = "rio-terminal"))]
    pub(super) launcher: Option<super::wayland::Launcher>,
    pub(super) clone: super::clone::ClonePicker,
    pub(super) folder_search: FolderSearch,
    pub(super) folder_dialog_open: bool,
    pub(super) available_agents: Vec<AgentChoice>,
    pub(super) selection: usize,
    pub(super) input: Entity<InputState>,
}

pub(super) struct SessionRename {
    pub(super) agent_id: u64,
    pub(super) input: Entity<InputState>,
    pub(super) _subscription: Subscription,
}

pub(super) struct ConversationState {
    pub(super) renaming: Option<SessionRename>,
    pub(super) composer: Entity<TextareaState>,
    pub(super) max_rows: usize,
    pub(super) viewport_height: f32,
    pub(super) base_line_height: f32,
    pub(super) file_dialog_open: bool,
    pub(super) chat_list: ListState,
    pub(super) chat_list_agent: Option<u64>,
    pub(super) chat_rows: Vec<ChatRow>,
    pub(super) toggled_tool_groups: HashSet<(u64, usize)>,
    pub(super) expanded_tool_history: HashSet<(u64, usize)>,
    pub(super) expanded_tool_rows: HashSet<(u64, usize)>,
    pub(super) toggled_thought_rows: HashSet<(u64, usize)>,
    pub(super) thoughts_expanded: bool,
    pub(super) tool_activity_expanded: bool,
    pub(super) prompt_recall: Option<PromptRecall>,
    pub(super) slash_selection: usize,
    pub(super) slash_dismissed: bool,
    pub(super) file_search: Option<FileSearch>,
    pub(super) file_search_project: Option<usize>,
    pub(super) file_scan_tx: Sender<u64>,
    pub(super) file_scan_rx: Receiver<u64>,
    pub(super) file_scan_generation: u64,
    pub(super) file_selection: usize,
    pub(super) file_dismissed: bool,
}

pub(super) struct MobileState {
    pub(super) provider_input: Entity<InputState>,
    pub(super) server: Option<crate::mobile::Server>,
    pub(super) start_tx: Sender<Result<crate::mobile::Server, String>>,
    pub(super) start_rx: Receiver<Result<crate::mobile::Server, String>>,
    pub(super) loading: bool,
    pub(super) endpoint_id: Option<String>,
    pub(super) pairing_visible: bool,
    pub(super) revoke_confirm: Option<String>,
    pub(super) provider_prompt: Option<String>,
    pub(super) qr: Option<Vec<Vec<bool>>>,
    pub(super) last_snapshot: Option<Instant>,
}

impl DiffState {
    pub(super) fn set_source_files(&mut self, files: Vec<DiffFile>) {
        for comment in self.comments.values_mut().flatten() {
            comment.update_attachment(&files);
        }
        self.files = files;
    }

    pub(super) fn poll_results(&mut self, cx: &mut App) -> bool {
        let mut changed = false;
        while let Ok((request_id, result)) = self.rx.try_recv() {
            if request_id != self.request_id {
                continue;
            }
            self.loading = false;
            match result {
                Ok(DiffData::Full(files, stats, documents)) => {
                    if files != self.files {
                        self.viewer.update(cx, |state, cx| {
                            let existing: HashSet<_> = state
                                .files()
                                .iter()
                                .map(|file| file.path().clone())
                                .collect();
                            let new_paths: Vec<_> = documents
                                .iter()
                                .filter(|file| !existing.contains(file.path()))
                                .map(|file| file.path().clone())
                                .collect();
                            state.set_files(documents, cx);
                            for path in new_paths {
                                state.set_file_collapsed(&path, true, cx);
                            }
                        });
                        self.set_source_files(files);
                    }
                    self.counts = (!stats.is_empty()).then(|| {
                        stats.iter().copied().fold((0, 0), |total, count| {
                            (total.0 + count.0, total.1 + count.1)
                        })
                    });
                    self.file_stats = stats;
                    self.error = None;
                }
                Ok(DiffData::Counts(counts)) => {
                    self.counts = counts;
                    self.error = None;
                }
                Err(error) => {
                    self.counts = None;
                    self.set_source_files(Vec::new());
                    self.file_stats.clear();
                    self.error = Some(error);
                }
            }
            changed = true;
        }
        changed
    }
}

impl SyncState {
    pub(super) fn schedule(&mut self, source_projects: &[ProjectView]) {
        if !self.loading {
            let fetch_upstream = self.last_upstream_fetch.elapsed() >= Duration::from_secs(300);
            if fetch_upstream {
                self.last_upstream_fetch = Instant::now();
            }
            let refresh_remote =
                fetch_upstream || self.last_remote_sync.elapsed() >= Duration::from_secs(30);
            if refresh_remote {
                self.last_remote_sync = Instant::now();
            }
            let mut projects = Vec::new();
            for project in source_projects {
                let path = project.path.clone();
                let host = project.ssh_host.clone();
                let key = (path.clone(), host.clone());
                if self.in_progress.contains(&key)
                    || !(refresh_remote || host.is_none() || self.refresh_pending.contains(&key))
                {
                    continue;
                }
                let forced_fetch = self.refresh_pending.remove(&key);
                projects.push((path, host, fetch_upstream || forced_fetch));
            }
            projects.sort_by_key(|(_, host, _)| host.is_some());
            self.loading = true;
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                for (path, host, fetch) in projects {
                    let counts = host.as_ref().map_or_else(
                        || {
                            if fetch && !crate::git_sync::fetch(&path) {
                                None
                            } else {
                                crate::git_sync::counts(&path)
                            }
                        },
                        |host| crate::git_sync::remote_counts(host, &path, fetch),
                    );
                    if tx.send(SyncUpdate::Counts(path, host, counts)).is_err() {
                        return;
                    }
                }
                let _ = tx.send(SyncUpdate::Finished);
            });
        }
    }
}

impl ConversationState {
    pub(super) fn new(
        composer: Entity<TextareaState>,
        window: &Window,
        font_scale: f32,
        thoughts_expanded: bool,
        tool_activity_expanded: bool,
    ) -> Self {
        let (viewport_height, base_line_height) = Self::composer_geometry(window);
        let (file_scan_tx, file_scan_rx) = mpsc::channel();
        ConversationState {
            renaming: None,
            file_dialog_open: false,
            composer,
            max_rows: Self::composer_max_rows(viewport_height, base_line_height, font_scale),
            viewport_height,
            base_line_height,
            chat_list: ListState::new(0, ListAlignment::Bottom, px(300.)),
            chat_list_agent: None,
            chat_rows: Vec::new(),
            toggled_tool_groups: HashSet::new(),
            expanded_tool_history: HashSet::new(),
            expanded_tool_rows: HashSet::new(),
            toggled_thought_rows: HashSet::new(),
            thoughts_expanded,
            tool_activity_expanded,
            prompt_recall: None,
            slash_selection: 0,
            slash_dismissed: false,
            file_search: None,
            file_search_project: None,
            file_scan_tx,
            file_scan_rx,
            file_scan_generation: 0,
            file_selection: 0,
            file_dismissed: false,
        }
    }

    pub(super) fn composer_geometry(window: &Window) -> (f32, f32) {
        (
            f32::from(window.viewport_size().height),
            f32::from(
                window
                    .text_style()
                    .line_height_in_pixels(px(BASE_FONT_SIZE)),
            ),
        )
    }

    pub(super) fn composer_max_rows(
        viewport_height: f32,
        base_line_height: f32,
        font_scale: f32,
    ) -> usize {
        // Keep room for the header, controls, and some conversation above the draft.
        let available_height = viewport_height - 200.;
        (available_height / (base_line_height * font_scale))
            .floor()
            .max(1.) as usize
    }

    pub(super) fn new_composer(
        submit_on_enter: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<TextareaState> {
        let font_scale = f32::from(Theme::global(cx).font_size) / BASE_FONT_SIZE;
        let (viewport_height, base_line_height) = Self::composer_geometry(window);
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(
                    1,
                    Self::composer_max_rows(viewport_height, base_line_height, font_scale),
                )
                .submit_on_enter(submit_on_enter)
                .placeholder("Ask your agent…")
        })
    }

    pub(super) fn resize_composers(&mut self, font_scale: f32, cx: &mut Context<Workspace>) {
        let max_rows =
            Self::composer_max_rows(self.viewport_height, self.base_line_height, font_scale);
        if max_rows == self.max_rows {
            return;
        }
        self.max_rows = max_rows;
        self.composer
            .update(cx, |input, cx| input.set_auto_grow(1, max_rows, cx));
    }
}

impl PickerState {
    pub(super) fn open(
        &mut self,
        step: PickerStep,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        self.selection = 0;
        if matches!(step, PickerStep::Folders | PickerStep::ChangeFolder { .. }) {
            self.folder_search.set_query("");
        }
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder(
                match step {
                    PickerStep::CloneRepository => {
                        "Repository URL or git@host:owner/repository.git"
                    }
                    PickerStep::Agents { .. } => "Search installed agents or enter an ACP command…",
                    PickerStep::Folders | PickerStep::ChangeFolder { .. } => {
                        "Search recent folders or enter a local or SSH path…"
                    }
                },
                window,
                cx,
            );
            input.focus(window, cx);
        });
    }
}

impl MobileState {
    pub(super) fn link(&self, web_connect_url: Option<&str>) -> Option<String> {
        let endpoint_id = self.endpoint_id.as_ref()?;
        let token = self.server.as_ref()?.pairing_token.lock().ok()?.clone();
        let base = std::env::var("AGENTAPS_WEB_URL")
            .ok()
            .or_else(|| web_connect_url.map(str::to_owned))
            .unwrap_or_else(|| DEFAULT_WEB_CONNECT_URL.into());
        Some(format!(
            "{}#{}:{token}",
            base.trim_end_matches('#'),
            endpoint_id
        ))
    }
}
