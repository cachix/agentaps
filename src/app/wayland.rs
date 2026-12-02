use super::*;
use crate::wayland::{Launcher as LaunchSource, SessionDisplay, WindowPanel};

impl Workspace {
    pub(super) fn display_environment(
        displays: &mut HashMap<u64, SessionDisplay>,
        id: u64,
        source: LaunchSource,
    ) -> Vec<(String, String)> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Vec::new();
        }
        displays
            .entry(id)
            .or_default()
            .environment(id, source)
            .unwrap_or_else(|err| {
                eprintln!("Could not open session Wayland display: {err}");
                Vec::new()
            })
    }

    pub(super) fn session_window_panel(
        &self,
        session: SessionLocation,
        cx: &App,
    ) -> Option<Entity<WindowPanel>> {
        let id = self.projects[session.project_index].agents[session.agent_index]
            .config
            .id;
        let display = self.displays.get(&id)?;
        if !display.showing {
            return None;
        }
        let panel = display.panel.as_ref()?;
        panel.read(cx).has_windows().then(|| panel.clone())
    }

    pub(super) fn poll_displays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.displays.is_empty() {
            return;
        }
        let visible: HashSet<_> = self
            .pane_layout
            .root
            .panes()
            .into_iter()
            .filter_map(|(id, _)| {
                let session = self.pane_session(id)?;
                Some(
                    self.projects[session.project_index].agents[session.agent_index]
                        .config
                        .id,
                )
            })
            .collect();
        let obscured = self.settings.is_some()
            || self.mobile_access.pairing_visible
            || self.mobile_access.provider_prompt.is_some();
        let live: HashSet<_> = self
            .projects
            .iter()
            .flat_map(|project| &project.agents)
            .filter(|agent| !agent.config.archived)
            .map(|agent| agent.config.id)
            .collect();
        let mut return_focus = None;
        #[cfg(feature = "rio-terminal")]
        let focused_shell = self.focused_shell(window, cx);
        #[cfg(not(feature = "rio-terminal"))]
        let focused_shell: Option<u64> = None;
        let active = self.view.displayed_session().map(|s| {
            self.projects[s.project_index].agents[s.agent_index]
                .config
                .id
        });
        let typing = self.composer_focused(window, cx) || focused_shell.is_some();
        let narrow = self
            .pane_bounds
            .get(&self.pane_id)
            .is_some_and(|b| f32::from(b.get().size.width) < 720.);
        let mut changed = false;
        self.displays.retain(|id, display| {
            if !live.contains(id) {
                changed |= display.attached;
                return false;
            }
            if let Err(err) = display.poll(window, cx) {
                self.notice = Some(Notice::Error(format!(
                    "Could not open session window: {err}"
                )));
                changed = true;
            }
            let attached = display
                .panel
                .as_ref()
                .is_some_and(|panel| panel.read(cx).has_windows());
            if let Some(panel) = &display.panel {
                let launch = panel.read(cx).last_launch();
                if let Some((wid, source)) = launch
                    && display.last_launch != Some(wid)
                {
                    display.last_launch = Some(wid);
                    let here = active == Some(*id) && window.is_window_active() && !obscured;
                    let shell_launch =
                        source == LaunchSource::Terminal && focused_shell == Some(*id) && here;
                    if shell_launch {
                        display.showing = true;
                        display.return_to_shell = shell_launch;
                        panel.update(cx, |p, cx| {
                            p.select(wid);
                            p.focus(window, cx);
                        });
                    } else if !display.attached {
                        display.showing = !(here && narrow && typing);
                        display.return_to_shell = false;
                    }
                    changed = true;
                }
                if display.attached && !attached {
                    display.showing = false;
                    if active == Some(*id) && panel.read(cx).focused(window) {
                        return_focus = Some(*id);
                    }
                }
            }
            if let Some(panel) = &display.panel {
                panel.update(cx, |panel, _| {
                    panel.set_visible(
                        display.showing && attached && !obscured && visible.contains(id),
                        window,
                    )
                });
            }
            changed |= attached != display.attached;
            display.attached = attached;
            true
        });
        if let Some(id) = return_focus {
            self.focus_app_launcher(id, window, cx);
        }
        if changed {
            cx.notify();
        }
    }
}

impl Workspace {
    pub(super) fn prepare_app_archive(
        &mut self,
        project_index: usize,
        agent: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        #[cfg(feature = "rio-terminal")]
        if agent.is_none() && self.picker_launch_pending_in(project_index) {
            self.notice = Some(Notice::Info(
                "An app is opening. Try archiving again when it finishes.".into(),
            ));
            cx.notify();
            return true;
        }
        for (index, entry) in self.projects[project_index].agents.iter().enumerate() {
            if agent.is_some_and(|i| i != index) || entry.config.archived {
                continue;
            }
            let Some(display) = self.displays.get_mut(&entry.config.id) else {
                continue;
            };
            if let Err(err) = display.poll(window, cx) {
                self.notice = Some(Notice::Error(err.to_string()));
                cx.notify();
                return true;
            }
            if display.launch_pending() {
                self.notice = Some(Notice::Info(
                    "An app is opening. Try archiving again when it finishes.".into(),
                ));
                cx.notify();
                return true;
            }
            if let Some(panel) = display.panel.clone().filter(|p| p.read(cx).has_windows()) {
                display.showing = true;
                self.show_session(
                    SessionLocation {
                        project_index,
                        agent_index: index,
                    },
                    window,
                    cx,
                );
                panel.update(cx, |p, cx| p.focus(window, cx));
                self.notice = Some(Notice::Info(
                    "Save your work and close the app windows, then archive again.".into(),
                ));
                cx.notify();
                return true;
            }
        }
        false
    }

    fn focus_app_launcher(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "rio-terminal")]
        if self.displays.get(&id).is_some_and(|d| d.return_to_shell)
            && self.focus_terminal(id, window, cx)
        {
            return;
        }
        #[cfg(not(feature = "rio-terminal"))]
        let _ = id;
        self.focus_session_input(window, cx);
    }

    pub(super) fn toggle_apps(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(display) = self.displays.get_mut(&id).filter(|d| d.attached) {
            display.showing = !display.showing;
            if display.showing {
                if let Some(panel) = &display.panel {
                    panel.update(cx, |p, cx| p.focus(window, cx));
                }
            } else {
                self.focus_app_launcher(id, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn app_window_menu(
        view: &Entity<Self>,
        mut menu: gpui_kit::component::menu::PopupMenu,
        pane: u64,
        id: u64,
        cx: &App,
    ) -> gpui_kit::component::menu::PopupMenu {
        if let Some(panel) = view
            .read(cx)
            .displays
            .get(&id)
            .and_then(|d| d.panel.as_ref())
        {
            let state = panel.read(cx);
            if state.windows().len() > 1 {
                for (wid, title) in state.windows() {
                    let wid = *wid;
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(title.clone())
                            .checked(Some(wid) == state.active())
                            .on_click(move |_, window, cx| {
                                view.update(cx, |this, cx| {
                                    if !this.activate_session_pane(pane, id, cx) {
                                        return;
                                    }
                                    if let Some(display) = this.displays.get_mut(&id)
                                        && let Some(p) = &display.panel
                                    {
                                        display.showing = true;
                                        p.read(cx).select(wid);
                                        p.update(cx, |p, cx| p.focus(window, cx));
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
            }
            let p = panel.clone();
            menu = menu.item(
                PopupMenuItem::new("Close window")
                    .icon(IconName::Close)
                    .on_click(move |_, _, cx| p.read(cx).close_active()),
            );
        }
        menu
    }
}

#[cfg(feature = "rio-terminal")]
pub(super) use picker::Launcher;

#[cfg(feature = "rio-terminal")]
mod picker;
