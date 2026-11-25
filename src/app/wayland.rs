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
                    let from_field = source == LaunchSource::Chat
                        && here
                        && self.app_launcher.as_ref().is_some_and(|f| {
                            f.session == *id && f.input.read(cx).focus_handle(cx).is_focused(window)
                        });
                    if shell_launch || from_field {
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

pub(super) struct Launcher {
    session: u64,
    input: Entity<InputState>,
    busy: bool,
    error: Option<String>,
    _submit: Subscription,
}

impl Workspace {
    pub(super) fn prepare_app_archive(
        &mut self,
        project_index: usize,
        agent: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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

    pub(super) fn app_available(&self, location: SessionLocation) -> bool {
        let project = &self.projects[location.project_index];
        project.ssh_host.is_none()
            && !project.agents[location.agent_index].config.archived
            && std::env::var_os("WAYLAND_DISPLAY").is_some()
    }

    pub(super) fn open_launcher(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("App command and arguments"));
        let submit = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.launch_from_chat(false, window, cx),
            InputEvent::Change => {
                if let Some(form) = &mut this.app_launcher {
                    form.error = None;
                }
                cx.notify();
            }
            _ => {}
        });
        self.app_launcher = Some(Launcher {
            session: id,
            input: input.clone(),
            busy: false,
            error: None,
            _submit: submit,
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn launch_from_chat(&mut self, desktop: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.app_launcher else {
            return;
        };
        if form.busy {
            return;
        }
        let Ok(args) = shell_words::split(form.input.read(cx).value().as_ref()) else {
            form.error = Some("Check the quotes in the command.".into());
            cx.notify();
            return;
        };
        let Some((program, arguments)) = args.split_first() else {
            return;
        };
        let id = form.session;
        let input = form.input.clone();
        let Some(loc) = self.session_location(id) else {
            return;
        };
        if !self.app_available(loc) {
            return;
        }
        let mut command = if desktop {
            let mut cmd = smol::process::Command::new(program);
            cmd.args(arguments);
            cmd
        } else {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let mut cmd = smol::process::Command::new(exe);
            cmd.arg("app").args(&args).envs(Self::display_environment(
                &mut self.displays,
                id,
                LaunchSource::Chat,
            ));
            cmd
        };
        command.current_dir(&self.projects[loc.project_index].path);
        let form = self.app_launcher.as_mut().unwrap();
        form.busy = true;
        form.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = if desktop {
                command.spawn().map(|_| None).map_err(|e| e.to_string())
            } else {
                match command.output().await {
                    Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                        .trim()
                        .strip_prefix("Opened window ")
                        .and_then(|s| s.parse::<u64>().ok())
                        .map(Some)
                        .ok_or_else(|| "Missing window identifier".to_owned()),
                    Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
                    Err(e) => Err(e.to_string()),
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(form) = this.app_launcher.as_mut().filter(|f| f.input == input) else {
                    return;
                };
                form.busy = false;
                match result {
                    Err(err) => form.error = Some(err),
                    Ok(wid) => {
                        let focused = form.input.read(cx).focus_handle(cx).is_focused(window);
                        this.app_launcher = None;
                        if focused
                            && let Some(wid) = wid
                            && let Some(display) = this.displays.get_mut(&id)
                            && let Some(panel) = &display.panel
                        {
                            display.showing = true;
                            display.return_to_shell = false;
                            panel.update(cx, |p, cx| {
                                p.select(wid);
                                p.focus(window, cx);
                            });
                        } else if focused {
                            this.focus_session_input(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn launcher_row(&self, id: u64, cx: &Context<Self>) -> Option<gpui_kit::Div> {
        let form = self.app_launcher.as_ref().filter(|f| f.session == id)?;
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&form.input).disabled(form.busy)),
            )
            .child(
                Button::new(("launch-app", id))
                    .label(if form.busy { "Opening…" } else { "Open" })
                    .compact()
                    .disabled(form.busy || form.input.read(cx).value().trim().is_empty())
                    .on_click(self.pane_listener(cx, |this, _, window, cx| {
                        this.launch_from_chat(false, window, cx)
                    })),
            );
        Some(div().px_4().py_1().flex().flex_col().child(row).when_some(
            form.error.clone(),
            |d, error| {
                d.child(div().text_sm().child(error)).child(
                    Button::new(("launch-desktop", id))
                        .ghost()
                        .compact()
                        .label("Open on desktop")
                        .on_click(self.pane_listener(cx, |this, _, window, cx| {
                            this.launch_from_chat(true, window, cx)
                        })),
                )
            },
        ))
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
        if self.app_launcher.as_ref().is_some_and(|f| f.session == id) {
            self.app_launcher = None;
            self.focus_session_input(window, cx);
        } else if let Some(display) = self.displays.get_mut(&id).filter(|d| d.attached) {
            display.showing = !display.showing;
            if display.showing {
                if let Some(panel) = &display.panel {
                    panel.update(cx, |p, cx| p.focus(window, cx));
                }
            } else {
                self.focus_app_launcher(id, window, cx);
            }
        } else {
            self.open_launcher(id, window, cx);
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
                    .on_click(move |_, _, cx| p.read(cx).close_active()),
            );
        }
        menu
    }
}
