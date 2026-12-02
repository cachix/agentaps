use super::*;
use futures_util::FutureExt;

pub(in crate::app) struct Launcher {
    input: Entity<InputState>,
    pending: Option<PendingApp>,
    error: Option<String>,
    _submit: Subscription,
}

struct PendingApp {
    display: SessionDisplay,
    result: smol::Task<anyhow::Result<u64>>,
    directory: PathBuf,
    program: String,
}

impl Launcher {
    fn new(pane: u64, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("App command and arguments"));
        let submit = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Focus => {
                    if this.activate_pane(pane, cx)
                        && matches!(event, InputEvent::PressEnter { .. })
                    {
                        this.launch_picker_app(false, cx);
                    }
                }
                InputEvent::Change => {
                    this.with_pane(pane, cx, |this, cx| {
                        if let Some(form) = &mut this.picker.launcher
                            && form.input == *input
                        {
                            form.error = None;
                            cx.notify();
                        }
                    });
                }
                _ => {}
            },
        );
        Self {
            input,
            pending: None,
            error: None,
            _submit: submit,
        }
    }
}

impl Workspace {
    pub(super) fn picker_launch_pending_in(&self, project_index: usize) -> bool {
        let project = &self.projects[project_index];
        if project.ssh_host.is_some() {
            return false;
        }
        std::iter::once(&self.picker)
            .chain(self.inactive_panes.values().map(|pane| &pane.picker))
            .filter_map(|picker| picker.launcher.as_ref()?.pending.as_ref())
            .any(|launch| launch.directory == project.path)
    }

    pub(in crate::app) fn prepare_picker_launcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.launcher.is_some()
            || !matches!(
                self.view,
                WorkspaceView::NewSession {
                    step: PickerStep::Folders | PickerStep::Agents { .. },
                    ..
                }
            )
            || !self.can_new_terminal_pane()
            || std::env::var_os("WAYLAND_DISPLAY").is_none()
        {
            return;
        }
        self.picker.launcher = Some(Launcher::new(self.pane_id, window, cx));
    }

    fn launch_picker_app(&mut self, desktop: bool, cx: &mut Context<Self>) {
        let project = self
            .terminal_project(self.pane_id)
            .and_then(|i| self.projects.get(i));
        if project.is_some_and(|p| p.ssh_host.is_some()) {
            return;
        }
        let Some(form) = self.picker.launcher.as_mut() else {
            return;
        };
        if form.pending.is_some() {
            return;
        }
        let launch = || -> anyhow::Result<Option<PendingApp>> {
            let args = shell_words::split(&form.input.read(cx).value())
                .map_err(|_| anyhow::anyhow!("Check the quotes in the command."))?;
            let Some((program, arguments)) = args.split_first() else {
                return Ok(None);
            };
            let directory = match project {
                Some(p) => p.path.clone(),
                None => etcetera::home_dir()?,
            };
            if desktop {
                smol::process::Command::new(program)
                    .args(arguments)
                    .current_dir(directory)
                    .spawn()?;
                return Ok(None);
            }
            let mut display = SessionDisplay::default();
            let mut command = smol::process::Command::new(std::env::current_exe()?);
            command
                .arg("app")
                .args(&args)
                .envs(display.environment(form.input.entity_id().as_u64(), LaunchSource::Picker)?)
                .current_dir(&directory)
                .kill_on_drop(true);
            let result = smol::spawn(async move {
                let out = command.output().await?;
                anyhow::ensure!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
                String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .strip_prefix("Opened window ")
                    .and_then(|id| id.parse().ok())
                    .ok_or_else(|| anyhow::anyhow!("The app closed before its window opened."))
            });
            Ok(Some(PendingApp {
                display,
                directory,
                program: program.clone(),
                result,
            }))
        };
        match launch() {
            Ok(pending) => {
                form.pending = pending;
                form.error = None;
            }
            Err(err) => form.error = Some(err.to_string()),
        }
        cx.notify();
    }

    pub(in crate::app) fn poll_picker_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.picker.launcher else {
            return;
        };
        let Some(pending) = &mut form.pending else {
            return;
        };
        let result = match pending.display.poll(window, cx) {
            Ok(()) => match (&mut pending.result).now_or_never() {
                Some(result) => result,
                None => return,
            },
            Err(error) => Err(error),
        };
        let mut pending = form.pending.take().unwrap();
        let wid = match result {
            Ok(wid) => wid,
            Err(error) => {
                form.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let focus = self.pane_layout.focused == self.pane_id
            && window.is_window_active()
            && self.pane_focus.contains_focused(window, cx)
            && self.settings.is_none();
        let project_index = self.ensure_project(pending.directory, None);
        let name = Path::new(&pending.program)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&pending.program);
        let (id, agent_index) =
            self.create_session_for_project(project_index, Vec::new(), Some(name.into()), true, cx);
        pending.display.last_launch = Some(wid);
        pending.display.attached = true;
        pending.display.showing = true;
        pending.display.return_to_shell = true;
        if let Some(panel) = &pending.display.panel {
            panel.read(cx).select(wid);
        }
        self.displays.insert(id, pending.display);
        self.set_pane_view(
            WorkspaceView::Conversation(SessionLocation {
                project_index,
                agent_index,
            }),
            window,
            cx,
        );
        self.start_terminal(id, false, window, cx);
        if focus {
            self.focus_session_input(window, cx);
        }
        self.persist();
        cx.notify();
    }

    pub(in crate::app) fn picker_launcher_row(&self, cx: &Context<Self>) -> Option<gpui_kit::Div> {
        let form = self.picker.launcher.as_ref()?;
        let busy = form.pending.is_some();
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&form.input).readonly(busy)),
            )
            .child(
                Button::new(("launch-app", self.pane_id))
                    .compact()
                    .icon(gpui_kit::assets::IconName::Play)
                    .label(if busy { "Opening…" } else { "Open app" })
                    .disabled(busy || form.input.read(cx).value().trim().is_empty())
                    .on_click(
                        self.pane_listener(cx, |this, _, _, cx| this.launch_picker_app(false, cx)),
                    ),
            );
        Some(div().flex().flex_col().gap_1().child(row).when_some(
            form.error.clone(),
            |d, error| {
                d.child(div().text_sm().child(error)).child(
                    Button::new(("launch-desktop", self.pane_id))
                        .ghost()
                        .compact()
                        .self_start()
                        .icon(gpui_kit::assets::IconName::ExternalLink)
                        .label("Open on desktop")
                        .on_click(
                            self.pane_listener(cx, |this, _, _, cx| {
                                this.launch_picker_app(true, cx)
                            }),
                        ),
                )
            },
        ))
    }
}

#[cfg(test)]
impl Launcher {
    pub(in crate::app) fn verify_invalid_command(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let form = Self::new(workspace.pane_id, window, cx);
        form.input
            .update(cx, |input, cx| input.set_value("editor 'notes", window, cx));
        workspace.picker.launcher = Some(form);
        let view = workspace.view;
        let session_count =
            |ws: &Workspace| ws.projects.iter().map(|p| p.agents.len()).sum::<usize>();
        let sessions = session_count(workspace);
        workspace.launch_picker_app(false, cx);
        let form = workspace.picker.launcher.as_ref().unwrap();
        assert!(form.error.as_ref().unwrap().contains("quotes"));
        assert_eq!(form.input.read(cx).value().as_str(), "editor 'notes");
        assert!(form.pending.is_none());
        assert_eq!(workspace.view, view);
        assert_eq!(session_count(workspace), sessions);
    }
}
