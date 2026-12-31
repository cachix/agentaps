//! Pane-local presentation state. The focused pane occupies the workspace's
//! existing view slots; inactive panes retain the same complete state.
use super::*;
use crate::panes::{Direction, Layout, Node};

mod gesture;
pub(super) mod keyboard;
pub(super) use gesture::PaneGesture;

type PaneListener<E> = Box<dyn Fn(&E, &mut Window, &mut App)>;

pub(super) struct PaneState {
    pub(super) focus: gpui_kit::FocusHandle,
    view: WorkspaceView,
    pub(super) conversation: ConversationState,
    pub(super) picker: PickerState,
}

impl Workspace {
    fn pane_view(&self, id: u64) -> Option<WorkspaceView> {
        if id == self.pane_id {
            Some(self.view)
        } else {
            Some(self.inactive_panes.get(&id)?.view)
        }
    }

    pub(super) fn pane_session(&self, id: u64) -> Option<SessionLocation> {
        self.pane_view(id)?.displayed_session()
    }

    pub(super) fn pane_color(&self, id: u64) -> Option<ProjectColor> {
        let marker = self.pane_layout.marker(id)?;
        if self.inactive_panes.is_empty() {
            marker.color
        } else {
            Some(marker.color())
        }
    }

    pub(super) fn session_pane(&self, session: SessionLocation) -> Option<u64> {
        self.pane_layout
            .root
            .find_pane(|id, _| self.pane_session(id) == Some(session))
            .map(|(id, _)| id)
    }

    pub(super) fn pane_diff_counts(&self, project_index: usize) -> Option<(usize, usize)> {
        let project = &self.projects[project_index];
        if project.ssh_host.is_some() {
            return None;
        }
        let focused_project = self
            .pane_session(self.pane_layout.focused)
            .map(|session| session.project_index);
        let counts = if focused_project == Some(project_index) && !self.diff.loading {
            self.diff.counts
        } else {
            self.diff.pane_counts.counts.get(&project.path).copied()
        };
        Some(counts.unwrap_or_default())
    }

    fn swap_pane(&mut self, id: u64) -> bool {
        if self.pane_id == id {
            return true;
        }
        let Some(mut state) = self.inactive_panes.remove(&id) else {
            return false;
        };
        std::mem::swap(&mut self.pane_focus, &mut state.focus);
        std::mem::swap(&mut self.view, &mut state.view);
        std::mem::swap(&mut self.conversation, &mut state.conversation);
        std::mem::swap(&mut self.picker, &mut state.picker);
        self.inactive_panes.insert(self.pane_id, state);
        self.pane_id = id;
        true
    }

    /// Lazy list rendering needs the originating pane without changing focus.
    pub(super) fn with_pane<R>(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> Option<R> {
        let previous = self.pane_id;
        if !self.swap_pane(id) {
            return None;
        }
        let result = f(self, cx);
        self.swap_pane(previous);
        Some(result)
    }

    pub(super) fn activate_pane(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let previous_project = self
            .pane_session(self.pane_layout.focused)
            .map(|session| session.project_index);
        if !self.swap_pane(id) {
            return false;
        }
        if self.pane_layout.focused != id {
            self.advance.claim(id);
            self.pane_layout.focused = id;
            self.persistence.dirty = true;
            let project = self
                .view
                .displayed_session()
                .map(|session| session.project_index);
            if previous_project != project {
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
                if let Some(session) = self.view.displayed_session() {
                    self.refresh_diff(session.project_index, cx);
                }
            }
            self.mark_displayed_agent_viewed();
            cx.notify();
        }
        true
    }

    pub(super) fn activate_keyboard_pane(&mut self, window: &Window, cx: &mut Context<Self>) {
        let id = self
            .inactive_panes
            .iter()
            .find_map(|(&id, state)| state.focus.contains_focused(window, cx).then_some(id));
        if let Some(id) = id {
            self.activate_pane(id, cx);
        }
    }

    pub(super) fn pane_listener<
        E: ?Sized,
        F: Fn(&mut Self, &E, &mut Window, &mut Context<Self>) + 'static,
    >(
        &self,
        cx: &Context<Self>,
        listener: F,
    ) -> PaneListener<E> {
        let pane_id = self.pane_id;
        let session = self.view.return_to().map(|location| {
            self.projects[location.project_index].agents[location.agent_index]
                .config
                .id
        });
        Box::new(cx.listener(move |this, event, window, cx| {
            if this.activate_pane(pane_id, cx) {
                let current = this.view.return_to().map(|location| {
                    this.projects[location.project_index].agents[location.agent_index]
                        .config
                        .id
                });
                if current == session {
                    listener(this, event, window, cx);
                }
            }
        }))
    }

    pub(super) fn activate_session_pane(
        &mut self,
        pane_id: u64,
        session_id: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.activate_pane(pane_id, cx) {
            return false;
        }
        self.view.displayed_session().is_some_and(|location| {
            self.projects[location.project_index].agents[location.agent_index]
                .config
                .id
                == session_id
        })
    }

    pub(super) fn session_location(&self, id: u64) -> Option<SessionLocation> {
        self.projects
            .iter()
            .enumerate()
            .find_map(|(project_index, project)| {
                project
                    .agents
                    .iter()
                    .position(|agent| agent.config.id == id && !agent.config.archived)
                    .map(|agent_index| SessionLocation {
                        project_index,
                        agent_index,
                    })
            })
    }

    pub(super) fn saved_pane_layout(&self) -> Layout {
        let mut layout = self.pane_layout.clone();
        for (id, _) in layout.root.panes() {
            let view = if id == self.pane_id {
                self.view
            } else {
                self.inactive_panes[&id].view
            };
            let session = view.return_to().and_then(|location| {
                self.projects
                    .get(location.project_index)
                    .and_then(|project| project.agents.get(location.agent_index))
                    .map(|agent| agent.config.id)
            });
            if let Some(Node::Pane { session: saved, .. }) = layout.root.find_mut(id) {
                *saved = session;
            }
        }
        layout
    }

    fn add_pane_state(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let composer =
            ConversationState::new_composer(self.composer_submits_on_enter(), window, cx);
        self.subscribe_composer(&composer, window, cx);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search recent folders or enter a local or SSH path…")
        });
        self.subscribe_picker(&input, window, cx);
        let clone = clone::ClonePicker::new(window, cx);
        self.subscribe_clone_name(&clone.name, window, cx);
        let folders = self
            .projects
            .iter()
            .map(|project| PathBuf::from(project.display_path()))
            .collect();
        self.inactive_panes.insert(
            id,
            PaneState {
                focus: cx.focus_handle(),
                view: WorkspaceView::Empty,
                conversation: ConversationState::new(
                    composer,
                    window,
                    self.font_scale,
                    self.conversation.thoughts_expanded,
                    self.conversation.tool_activity_expanded,
                ),
                picker: PickerState {
                    clone,
                    folder_search: FolderSearch::new(folders),
                    folder_dialog_open: false,
                    available_agents: self.picker.available_agents.clone(),
                    selection: 0,
                    input,
                },
            },
        );
    }

    pub(super) fn restore_panes(
        &mut self,
        saved: Option<Layout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut layout) = saved else {
            return;
        };
        let valid = self
            .projects
            .iter()
            .flat_map(|project| &project.agents)
            .filter(|agent| !agent.config.archived)
            .map(|agent| agent.config.id)
            .collect::<Vec<_>>();
        self.next_pane_id = layout.normalize(&valid);
        let panes = layout.root.panes();
        // Transfer the initial presentation into the first restored pane.
        self.pane_id = panes[0].0;
        self.pane_layout = layout;
        for &(id, _) in panes.iter().skip(1) {
            self.add_pane_state(id, window, cx);
        }
        for (id, session) in panes {
            self.with_pane(id, cx, |this, cx| {
                let view = session
                    .and_then(|id| this.session_location(id))
                    .map(WorkspaceView::Conversation)
                    .unwrap_or(WorkspaceView::Empty);
                this.set_pane_view(view, window, cx);
            });
        }
        self.swap_pane(self.pane_layout.focused);
        self.focus_pane_content(window, cx);
    }

    pub(super) fn split_pane(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.split_pane_at(self.pane_id, direction, window, cx) {
            self.open_picker(PickerStep::Folders, window, cx);
            self.persist();
            cx.notify();
        }
    }

    pub(super) fn split_pane_at(
        &mut self,
        target: u64,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_split_pane(target, direction) {
            return false;
        }
        let mut layout = self.saved_pane_layout();
        let split_id = self.next_pane_id;
        let pane_id = split_id + 1;
        if !layout.split(target, direction, split_id, pane_id) {
            return false;
        }
        // activate_pane must observe the focus change to refresh the shared diff.
        layout.focused = self.pane_layout.focused;
        self.next_pane_id += 2;
        self.add_pane_state(pane_id, window, cx);
        self.pane_layout = layout;
        self.activate_pane(pane_id, cx);
        true
    }

    pub(super) fn open_session_to_side(
        &mut self,
        location: SessionLocation,
        target: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config = &self.projects[location.project_index].agents[location.agent_index].config;
        let archived = config.archived;
        let id = config.id;
        if !archived
            && self
                .pane_layout
                .root
                .panes()
                .into_iter()
                .any(|(_, session)| session == Some(id))
        {
            self.show_session(location, window, cx);
            return;
        }
        if !self.split_pane_at(target, Direction::Right, window, cx) {
            self.notice = Some(Notice::Info(
                "A wider pane is needed to open to the side".into(),
            ));
            cx.notify();
            return;
        }
        if archived {
            self.set_archived(
                location.project_index,
                location.agent_index,
                false,
                window,
                cx,
            );
        } else {
            self.show_session(location, window, cx);
            self.persist();
        }
    }

    pub(super) fn can_split_pane(&self, pane_id: u64, direction: Direction) -> bool {
        let Some(bounds) = self.pane_bounds.get(&pane_id).map(|bounds| bounds.get()) else {
            return false;
        };
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        match direction {
            Direction::Right => width >= crate::panes::MIN_WIDTH * 2. + crate::panes::DIVIDER,
            Direction::Down => height >= crate::panes::MIN_HEIGHT * 2. + crate::panes::DIVIDER,
        }
    }

    fn terminal_project(&self, pane_id: u64) -> Option<usize> {
        match self.pane_view(pane_id)? {
            WorkspaceView::NewSession {
                step: PickerStep::Agents { project_index },
                ..
            } => Some(project_index),
            WorkspaceView::NewSession {
                step: PickerStep::ChangeFolder { session },
                ..
            } => Some(session.project_index),
            view => view.return_to().map(|session| session.project_index),
        }
    }

    pub(super) fn can_new_terminal_pane(&self) -> bool {
        self.can_new_terminal_at(self.pane_id)
    }

    pub(super) fn can_new_terminal_at(&self, pane_id: u64) -> bool {
        cfg!(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        )) && self
            .terminal_project(pane_id)
            .is_none_or(|index| self.projects[index].ssh_host.is_none())
    }

    pub(super) fn new_terminal_pane(
        &mut self,
        direction: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_new_terminal_pane()
            || direction.is_some_and(|direction| !self.can_split_pane(self.pane_id, direction))
        {
            return;
        }
        #[cfg(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        ))]
        {
            let project = match self.terminal_project(self.pane_id) {
                Some(index) => index,
                None => match etcetera::home_dir() {
                    Ok(path) => self.ensure_project(path, None),
                    Err(error) => {
                        self.notice = Some(Notice::Error(format!(
                            "Could not open home folder: {error}"
                        )));
                        cx.notify();
                        return;
                    }
                },
            };
            if let Some(direction) = direction
                && !self.split_pane_at(self.pane_id, direction, window, cx)
            {
                return;
            }
            self.create_terminal_session(project, window, cx);
        }
        #[cfg(not(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        )))]
        let _ = (direction, window, cx);
    }

    pub(super) fn can_close_pane(&self) -> bool {
        !self.inactive_panes.is_empty() || self.view != WorkspaceView::Empty
    }

    fn focus_pane_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.view {
            WorkspaceView::NewSession { .. } => self
                .picker
                .input
                .update(cx, |input, cx| input.focus(window, cx)),
            _ if self.view.displayed_session().is_some() => self.focus_session_input(window, cx),
            _ => self.pane_focus.focus(window, cx),
        }
    }

    pub(super) fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.pane_id;
        if !self.pane_layout.close(id) {
            if self.can_close_pane() {
                self.set_pane_view(WorkspaceView::Empty, window, cx);
                self.focus_pane_content(window, cx);
                self.persist();
                cx.notify();
            }
            return;
        }
        let neighbor = self.pane_layout.focused;
        self.pane_layout.focused = id;
        self.activate_pane(neighbor, cx);
        self.inactive_panes.remove(&id);
        self.advance.claim(id);
        self.advance.held.remove(&id);
        self.pane_bounds.remove(&id);
        self.focus_pane_content(window, cx);
        self.persist();
        cx.notify();
    }

    pub(super) fn composer_pane(&self, input: &Entity<TextareaState>) -> Option<u64> {
        if self.conversation.composer.entity_id() == input.entity_id() {
            return Some(self.pane_id);
        }
        self.inactive_panes.iter().find_map(|(&id, state)| {
            (state.conversation.composer.entity_id() == input.entity_id()).then_some(id)
        })
    }

    pub(super) fn subscribe_picker(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._subscriptions.push(cx.subscribe_in(
            input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                let id = if this.picker.input.entity_id() == input.entity_id() {
                    Some(this.pane_id)
                } else {
                    this.inactive_panes.iter().find_map(|(&id, state)| {
                        (state.picker.input.entity_id() == input.entity_id()).then_some(id)
                    })
                };
                let Some(id) = id else {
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
                this.activate_pane(id, cx);
                match event {
                    InputEvent::Change => {
                        this.picker.selection = 0;
                        if matches!(
                            this.view,
                            WorkspaceView::NewSession {
                                step: PickerStep::CloneRepository,
                                ..
                            }
                        ) {
                            this.update_clone_name(window, cx);
                        }
                        if matches!(
                            this.view,
                            WorkspaceView::NewSession {
                                step: PickerStep::Folders | PickerStep::ChangeFolder { .. },
                                ..
                            }
                        ) {
                            this.picker.folder_search.set_query(&input.read(cx).value());
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. }
                        if !this.shortcut_customized(Shortcut::Confirm) =>
                    {
                        this.confirm_picker(window, cx)
                    }
                    _ => {}
                }
            },
        ));
    }

    pub(super) fn tick_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, _) in self.pane_layout.root.panes() {
            self.with_pane(id, cx, |this, cx| {
                this.poll_clone(window, cx);
                if this.picker.folder_search.tick() {
                    cx.notify();
                }
                while let Ok(generation) = this.conversation.file_scan_rx.try_recv() {
                    if this.conversation.file_scan_generation == generation
                        && let Some(search) = this.conversation.file_search.as_mut()
                    {
                        search.scan_complete();
                        cx.notify();
                    }
                }
                if this
                    .conversation
                    .file_search
                    .as_mut()
                    .is_some_and(FileSearch::tick)
                {
                    cx.notify();
                }
            });
        }
    }
}

impl Workspace {
    /// Resolve leaves by stable session ID after controller lifecycle changes.
    pub(super) fn reconcile_panes(&mut self) {
        for (id, session) in self.pane_layout.root.panes() {
            let location = session.and_then(|session| self.session_location(session));
            let view = if id == self.pane_id {
                &mut self.view
            } else {
                &mut self.inactive_panes.get_mut(&id).unwrap().view
            };
            if matches!(view, WorkspaceView::Conversation(_)) {
                *view = location
                    .map(WorkspaceView::Conversation)
                    .unwrap_or(WorkspaceView::Empty);
            }
        }
    }
}
