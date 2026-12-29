use super::*;
use gpui_kit::SystemNotification;

#[derive(Clone, Copy)]
pub(super) struct Attention {
    finished: bool,
    requests: usize,
}

impl Workspace {
    pub(super) fn agent_location(&self, agent_id: u64) -> Option<SessionLocation> {
        self.projects
            .iter()
            .enumerate()
            .find_map(|(project_index, project)| {
                project
                    .agents
                    .iter()
                    .position(|agent| agent.config.id == agent_id)
                    .map(|agent_index| SessionLocation {
                        project_index,
                        agent_index,
                    })
            })
    }

    pub(super) fn attention(&self, agent_id: u64) -> Option<Attention> {
        self.agent_location(agent_id).map(|location| {
            let agent = &self.projects[location.project_index].agents[location.agent_index];
            Attention {
                finished: agent.status == Status::Done,
                requests: agent.pending_request_count(),
            }
        })
    }

    pub(super) fn notify_attention(
        &mut self,
        agent_id: u64,
        before: Option<Attention>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(before), Some(after)) = (before, self.attention(agent_id)) else {
            return;
        };
        let finished = after.finished && !before.finished;
        if self.advance.enabled && (finished || (before.requests == 0 && after.requests > 0)) {
            self.advance.ready_since.insert(agent_id, Instant::now());
            self.on_ready_sessions_changed(window, cx);
        }
        let body = if after.requests > before.requests {
            "Needs your input"
        } else if finished {
            "Finished"
        } else {
            return;
        };
        let Some(location) = self.agent_location(agent_id) else {
            return;
        };
        let on_screen = window.is_window_active()
            && window.is_visible()
            && self.settings.is_none()
            && self.view.displayed_session() == Some(location);
        if finished && !on_screen {
            self.pending_completions.insert(agent_id);
        }
        if !self.notifications || on_screen {
            return;
        }
        let project = &self.projects[location.project_index];
        let agent = &project.agents[location.agent_index];
        let project_name = project.path.file_name().map_or_else(
            || project.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let title = agent.config.session_title().map_or_else(
            || project_name.clone(),
            |session_title| format!("{project_name}: {session_title}"),
        );
        self.show_notification(
            SystemNotification {
                tag: agent_id.to_string().into(),
                title: title.into(),
                body: body.into(),
                actions: Vec::new(),
            },
            cx,
        );
    }

    pub(super) fn poll_completions(&mut self, window: &Window, cx: &mut Context<Self>) {
        if window.is_window_active()
            && window.is_visible()
            && self.settings.is_none()
            && let Some(session) = self.view.displayed_session()
        {
            let agent_id = self.projects[session.project_index].agents[session.agent_index]
                .config
                .id;
            self.pending_completions.remove(&agent_id);
        }
        self.update_tray(cx);
    }

    fn show_notification(&self, notification: SystemNotification, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if !cx.is_test() {
            if let Err(error) =
                self.notification_service
                    .show(crate::system_notifications::Notification {
                        tag: notification.tag.to_string(),
                        title: notification.title.to_string(),
                        body: notification.body.to_string(),
                    })
            {
                eprintln!("Could not show desktop notification: {error}");
            }
            return;
        }
        cx.show_system_notification(notification);
    }

    pub(super) fn poll_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if !cx.is_test() {
            for tag in self.notification_service.take_actions() {
                self.open_notified_session(&tag, window, cx);
            }
            if window.is_window_active()
                && self.settings.is_none()
                && let Some(session) = self.view.displayed_session()
            {
                self.notification_service.dismiss(
                    &self.projects[session.project_index].agents[session.agent_index]
                        .config
                        .id
                        .to_string(),
                );
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (window, cx);
    }

    pub(super) fn open_notified_session(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(location) = tag
            .parse()
            .ok()
            .and_then(|agent_id| self.agent_location(agent_id))
        else {
            return;
        };
        self.commit_text_settings(cx);
        self.settings = None;
        self.set_view(WorkspaceView::Conversation(location), window, cx);
        tray::show_window(window, cx);
        cx.notify();
    }

    pub(super) fn set_notifications(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled == self.notifications {
            return;
        }
        self.notifications = enabled;
        #[cfg(target_os = "linux")]
        if !enabled {
            self.notification_service.dismiss_all();
        }
        self.persist();
        cx.notify();
    }
}
