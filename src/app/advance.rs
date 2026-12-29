//! An accepted reply can hand focus to a ready session. The previous pane
//! remains available for follow-ups until the next draft starts.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Visible,
    Background,
}

#[derive(Default)]
pub(super) struct AutoAdvance {
    pub(super) enabled: bool,
    pub(super) held: HashSet<u64>,
    pub(super) ready_since: HashMap<u64, Instant>,
    pub(super) previous: Option<(u64, u64)>,
    // Pane and session IDs. Only a pane we left automatically can be refilled.
    released: Option<(u64, u64)>,
    // The session that sent or reviewed the last turn with no one ready.
    pub(super) waiting: Option<u64>,
    // One choice per draft, including an explicit decision to stay.
    destinations: HashMap<u64, Option<u64>>,
}

impl AutoAdvance {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub(super) fn claim(&mut self, pane: u64) {
        self.waiting = None;
        if self.released.is_some_and(|(id, _)| id == pane) {
            self.released = None;
        }
    }

    pub(super) fn forget(&mut self, id: u64) {
        if self.waiting == Some(id) {
            self.waiting = None;
        }
        self.ready_since.remove(&id);
        self.destinations.remove(&id);
        for target in self.destinations.values_mut() {
            if *target == Some(id) {
                *target = None;
            }
        }
        if self.previous.is_some_and(|(_, session)| session == id) {
            self.previous = None;
        }
    }
}

impl ConversationState {
    fn can_auto_advance(&self, id: u64) -> bool {
        !self.file_dialog_open
            && self.renaming.is_none()
            && (self.chat_list_agent != Some(id) || self.chat_list.is_following_tail())
    }
}

impl AgentView {
    pub(super) fn reviewable(&self) -> bool {
        self.status == Status::Done
            && !self.active_work
            && self.config.pending_prompts.is_empty()
            && self.pending_request_count() == 0
    }

    fn ready(&self) -> bool {
        !self.config.archived
            && !self.config.terminal
            && (self.pending_request_count() > 0 || self.reviewable())
    }
}

impl Workspace {
    pub(super) fn set_auto_advance(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.advance.enabled == enabled {
            return;
        }
        self.advance = AutoAdvance::new(enabled);
        self.mark_displayed_agent_viewed();
        self.persist();
        cx.notify();
    }

    pub(super) fn toggle_hold(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane_id;
        self.advance.claim(pane);
        if !self.advance.held.remove(&pane) {
            self.advance.held.insert(pane);
        }
        cx.notify();
    }

    fn advance_source(&self) -> Option<u64> {
        if !self.advance.enabled
            || self.settings.is_some()
            || self.advance.held.contains(&self.pane_id)
        {
            return None;
        }
        let session = self.view.highlighted_session()?;
        let agent = &self.projects[session.project_index].agents[session.agent_index];
        (!agent.config.terminal && !agent.config.archived && agent.pending_request_count() == 0)
            .then_some(agent.config.id)
    }

    pub(super) fn busy_editing(&self, id: u64, cx: &App) -> bool {
        self.composer_has_draft(id, cx)
            || self
                .voice_recording
                .as_ref()
                .is_some_and(|r| r.agent_id == id)
            || self.diff.comments.contains_key(&id)
    }

    // A picker reserves its previous session. Opening that session would
    // dismiss the picker and cancel any clone it is running.
    fn advance_target(&self, agent: &AgentView, cx: &App) -> Option<Target> {
        let id = agent.config.id;
        if agent.config.archived || agent.config.terminal || self.busy_editing(id, cx) {
            return None;
        }
        let Some(pane) = self.pane_layout.root.pane_for_session(id) else {
            return Some(Target::Background);
        };
        (pane != self.pane_id
            && !self.advance.held.contains(&pane)
            && self.pane_session(pane).is_some())
        .then_some(Target::Visible)
    }

    fn has_pending_target(&self, cx: &App) -> bool {
        self.projects.iter().flat_map(|p| &p.agents).any(|agent| {
            agent.status != Status::Error
                && (agent.active_work || !agent.config.pending_prompts.is_empty())
                && self.advance_target(agent, cx).is_some()
        })
    }

    pub(super) fn check_advance_wait(&mut self, cx: &App) {
        if self.advance.waiting.is_some() && !self.has_pending_target(cx) {
            self.advance.waiting = None;
        }
    }

    // Prefer a result already in view. Off screen, unblock questions and
    // permission requests first, then take completed turns in arrival order.
    fn next_ready(&self, background_only: bool, cx: &App) -> Option<u64> {
        self.projects
            .iter()
            .flat_map(|project| &project.agents)
            .filter(|agent| agent.ready())
            .filter_map(|agent| {
                let id = agent.config.id;
                let target = self.advance_target(agent, cx)?;
                if background_only && target == Target::Visible {
                    return None;
                }
                Some((
                    (
                        target,
                        agent.pending_request_count() == 0,
                        self.advance.ready_since.get(&id),
                    ),
                    id,
                ))
            })
            .min_by_key(|(priority, _)| *priority)
            .map(|(_, id)| id)
    }

    pub(super) fn advance_destination(&self, cx: &App) -> Option<SessionLocation> {
        let source = self.advance_source()?;
        let id = self.advance.destinations.get(&source).copied().flatten()?;
        let location = self.session_location(id)?;
        let agent = &self.projects[location.project_index].agents[location.agent_index];
        (agent.ready() && self.advance_target(agent, cx).is_some()).then_some(location)
    }

    pub(super) fn prepare_advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.advance_source() else {
            return;
        };
        if !self.composer_has_draft(source, cx) {
            self.advance.destinations.remove(&source);
        } else if !self.advance.destinations.contains_key(&source) {
            self.advance.waiting = None;
            self.refill_released_pane(window, cx);
            let target = self.next_ready(false, cx);
            self.advance.destinations.insert(source, target);
        }
    }

    fn refill_released_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pane, id)) = self.advance.released else {
            return;
        };
        if self.pane_id != self.pane_layout.focused
            || self.advance.held.contains(&pane)
            || self.settings.is_some()
            || pane == self.pane_id
        {
            return;
        }
        let Some(location) = self.pane_session(pane) else {
            return;
        };
        let agent = &self.projects[location.project_index].agents[location.agent_index];
        if agent.config.id != id
            || agent.ready()
            || agent.status == Status::Error
            || self.busy_editing(id, cx)
            || self
                .inactive_panes
                .get(&pane)
                .is_some_and(|state| !state.conversation.can_auto_advance(id))
        {
            self.advance.claim(pane);
            return;
        }
        let Some(next) = self
            .next_ready(true, cx)
            .and_then(|id| self.session_location(id))
        else {
            return;
        };
        self.with_pane(pane, cx, |this, cx| {
            this.set_pane_view(WorkspaceView::Conversation(next), window, cx);
        });
        cx.notify();
    }

    pub(super) fn on_ready_sessions_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.advance.released.is_none() && self.advance.waiting.is_none() {
            return;
        }
        let Some(location) = self.view.highlighted_session() else {
            self.advance.waiting = None;
            return;
        };
        let agent = &self.projects[location.project_index].agents[location.agent_index];
        let id = agent.config.id;
        if let Some(source) = self.advance.waiting {
            if self.advance_source() == Some(source)
                && !agent.ready()
                && agent.status != Status::Error
                && !self.busy_editing(source, cx)
                && self.composer_focused(window, cx)
                && self.conversation.can_auto_advance(source)
            {
                // A turn with another prompt queued isn't ready yet. Keep waiting.
                let Some(next) = self
                    .next_ready(false, cx)
                    .and_then(|id| self.session_location(id))
                else {
                    return;
                };
                if self.session_pane(next).is_none() {
                    self.refill_released_pane(window, cx);
                }
                self.finish_advance(source, Some(next), window, cx);
                return;
            }
            // This session finished first or the user took over.
            self.advance.waiting = None;
        }
        // While reading a result, keep the previous conversation in sight.
        if !agent.ready() || self.composer_has_draft(id, cx) {
            self.refill_released_pane(window, cx);
        }
    }

    pub(super) fn finish_advance(
        &mut self,
        source: u64,
        next: Option<SessionLocation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.advance.enabled {
            return;
        }
        self.advance.forget(source);
        if let Some(next) = next {
            self.advance.previous = Some((self.pane_id, source));
            self.advance.released = self.session_pane(next).map(|_| (self.pane_id, source));
            self.show_session(next, window, cx);
        } else if self.advance_source() == Some(source)
            && self.next_ready(false, cx).is_none()
            && self.has_pending_target(cx)
        {
            // Mouse actions can leave focus in the sidebar. A subsequent
            // focus change away from the composer still cancels the wait.
            self.focus_session_input(window, cx);
            self.advance.waiting = Some(source);
        }
    }

    pub(super) fn review_and_advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.view.highlighted_session() else {
            return;
        };
        let agent = &self.projects[session.project_index].agents[session.agent_index];
        let id = agent.config.id;
        if !self.advance.enabled || !agent.reviewable() || self.busy_editing(id, cx) {
            return;
        }
        let next = self.advance_source().and_then(|_| {
            self.refill_released_pane(window, cx);
            self.next_ready(false, cx)
                .and_then(|id| self.session_location(id))
        });
        self.projects[session.project_index].agents[session.agent_index].mark_viewed();
        self.finish_advance(id, next, window, cx);
        cx.notify();
    }

    pub(super) fn open_next_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.next_ready(true, cx)
            && let Some(next) = self.session_location(id)
        {
            if let Some(current) = self.advance_source() {
                self.advance.ready_since.insert(current, Instant::now());
            }
            self.show_session(next, window, cx);
        }
    }

    pub(super) fn return_to_previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pane, id)) = self.advance.previous else {
            return;
        };
        let Some(previous) = self.session_location(id) else {
            return;
        };
        if self.session_pane(previous).is_none()
            && !self.advance.held.contains(&pane)
            && let Some(current) = self.pane_session(pane)
            && !self.busy_editing(
                self.projects[current.project_index].agents[current.agent_index]
                    .config
                    .id,
                cx,
            )
        {
            self.activate_pane(pane, cx);
        }
        self.show_session(previous, window, cx);
    }
}
