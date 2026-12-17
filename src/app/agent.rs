use super::*;
use std::ops::{Deref, DerefMut};

/// The UI owns form entities; the controller owns protocol and session state.
pub(super) struct AgentView {
    pub(super) controller: SessionController,
    pub(super) elicitations: Vec<Elicitation>,
}

impl AgentView {
    pub(super) fn new(config: AgentConfig, images: ImageStore) -> Self {
        Self {
            controller: SessionController::new(config, images),
            elicitations: Vec::new(),
        }
    }

    pub(super) fn pending_request_count(&self) -> usize {
        self.elicitations.len() + self.permissions.len()
    }

    pub(super) fn has_sidebar_status(&self) -> bool {
        self.status != Status::Idle || self.pending_request_count() > 0
    }

    pub(super) fn supports_compaction(&self) -> bool {
        self.config
            .available_commands
            .iter()
            .any(|command| command.name == "compact")
    }

    pub(super) fn can_compact_context(&self) -> bool {
        self.supports_compaction()
            && matches!(self.status, Status::Idle | Status::Done)
            && self.connection.is_some()
            && self.session_id.is_some()
            && self.restoring.is_none()
            && !self.active_work
            && !self.setting_pending()
            && !self.auth_required
            && self.login.is_none()
            && !self.config.fork_pending
            && !self.config.was_working
            && self.config.pending_prompts.is_empty()
    }

    pub(super) fn snapshot(&self) -> AgentConfig {
        self.controller.snapshot()
    }
}

impl Deref for AgentView {
    type Target = SessionController;
    fn deref(&self) -> &Self::Target {
        &self.controller
    }
}

impl DerefMut for AgentView {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.controller
    }
}

impl Status {
    pub(crate) fn color(self) -> u32 {
        match self {
            Self::Connecting => STATUS_CONNECTING,
            Self::Idle => STATUS_IDLE,
            Self::Working => STATUS_WORKING,
            Self::Done => STATUS_DONE,
            Self::Error => STATUS_ERROR,
        }
    }
}
