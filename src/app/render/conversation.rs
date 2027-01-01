use super::*;
use crate::diff_view;
use gpui_kit::ExternalPaths;
use gpui_kit::assets::IconName;
use gpui_kit::base::Selectable;
use gpui_kit::component::attachment::{
    Attachment, AttachmentContent, AttachmentGroup, AttachmentMedia, AttachmentTitle,
};
use gpui_kit::component::button::{ButtonCustomVariant, DropdownButton};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::Scrollbar;

impl Workspace {
    pub(in crate::app) fn render_conversation(
        &self,
        mut chat: Div,
        project_index: usize,
        agent_index: usize,
        pane_width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = theme::palette(cx);
        let compact_header = pane_width < 600. * self.font_scale;
        let compact_footer = pane_width < 600. * self.font_scale;
        let project = &self.projects[project_index];
        let agent = &project.agents[agent_index];
        if agent.config.terminal {
            #[cfg(all(
                feature = "rio-terminal",
                any(target_os = "linux", target_os = "macos")
            ))]
            if let Some(terminal) = self.render_terminal(agent.config.id, cx) {
                return chat.child(terminal);
            }
            return chat
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .px_2()
                        .py_1()
                        .child(self.pane_controls(cx)),
                )
                .child(
                    div().flex_1().flex().items_center().justify_center().child(
                        Button::new(("start-terminal-session", agent.config.id))
                            .icon(IconName::SquareTerminal)
                            .label("Open terminal")
                            .disabled(!cfg!(all(
                                feature = "rio-terminal",
                                any(target_os = "linux", target_os = "macos")
                            )))
                            .on_click(self.pane_listener(cx, move |this, _, window, cx| {
                                #[cfg(all(
                                    feature = "rio-terminal",
                                    any(target_os = "linux", target_os = "macos")
                                ))]
                                this.toggle_active_terminal(window, cx);
                                #[cfg(not(all(
                                    feature = "rio-terminal",
                                    any(target_os = "linux", target_os = "macos")
                                )))]
                                let _ = (this, window, cx);
                            })),
                    ),
                );
        }
        let diff_counts = self.pane_diff_counts(project_index);
        let diff_shown = self.diff.visible
            && self.file_preview.is_none()
            && self
                .pane_session(self.pane_layout.focused)
                .is_some_and(|session| session.project_index == project_index);
        let (added, removed) = diff_counts.unwrap_or_default();
        let has_diff = added > 0 || removed > 0;
        let available_agents = self.picker.available_agents.clone();
        let current_command = agent.config.command.clone();
        let current_name = agent.name.clone();
        let pane_id = self.pane_id;
        let agent_id = agent.config.id;
        let view = cx.entity().clone();
        let agent_selector = div().flex().flex_shrink_0().items_center().child(
            Button::new(format!("agent-select-{}", agent.config.id))
                .ghost()
                .compact()
                .icon(
                    known_agent(&agent.config.command)
                        .map_or_else(|| Icon::new(IconName::Bot), agent_icon),
                )
                .label(agent.name.clone())
                .dropdown_caret(true)
                .dropdown_menu(move |mut menu, _, _| {
                    menu = menu
                        .check_side(gpui_kit::component::Side::Right)
                        .item(PopupMenuItem::label("Start a new session with"));
                    if !available_agents
                        .iter()
                        .any(|choice| choice.command == current_command)
                    {
                        let mut item = PopupMenuItem::new(current_name.clone())
                            .checked(true)
                            .disabled(true);
                        if let Some(known) = known_agent(&current_command) {
                            item = item.icon(agent_icon(known));
                        }
                        menu = menu.item(item);
                    }
                    for choice in &available_agents {
                        let current = choice.command == current_command;
                        let duplicate_name = available_agents
                            .iter()
                            .filter(|other| other.name == choice.name)
                            .count()
                            > 1;
                        let label = if duplicate_name {
                            format!("{} ({})", choice.name, choice.command[0])
                        } else {
                            choice.name.clone()
                        };
                        let choice = choice.clone();
                        let view = view.clone();
                        let mut item = PopupMenuItem::new(label);
                        if let Some(known) = known_agent(&choice.command) {
                            item = item.icon(agent_icon(known));
                        }
                        menu = menu.item(item.checked(current).disabled(current).on_click(
                            move |_, window, cx| {
                                view.update(cx, |this, cx| {
                                    if !this.activate_session_pane(pane_id, agent_id, cx) {
                                        return;
                                    }
                                    this.start_picked_agent(project_index, &choice, window, cx);
                                });
                            },
                        ));
                    }
                    let view = view.clone();
                    menu.item(PopupMenuItem::separator())
                        .item(
                            PopupMenuItem::new("Choose agent or custom command…")
                                .icon(IconName::SquareTerminal)
                                .on_click(move |_, window, cx| {
                                    view.update(cx, |this, cx| {
                                        if !this.activate_session_pane(pane_id, agent_id, cx) {
                                            return;
                                        }
                                        this.open_picker(
                                            PickerStep::Agents { project_index },
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .min_w(px(180.))
                        .max_h(px(320.))
                        .scrollable(true)
                }),
        );
        let location = project.display_path();
        let local_claude = project.ssh_host.is_none()
            && known_agent(&agent.config.command) == Some(KnownAgent::Claude);
        let can_sign_in = !agent.active_work && agent.login.is_none();
        let can_reset = agent
            .context
            .is_some_and(|(used, size)| used > 0 && size > 0)
            && !agent.active_work
            && !agent.setting_pending()
            && agent.status != Status::Connecting;
        let agent_controls = div()
            .flex()
            .flex_1()
            .when(compact_header, |controls| controls.flex_none().w_full())
            .min_w(px(0.))
            .items_center()
            .gap_2()
            .child(
                Self::render_quota(agent, palette).unwrap_or_else(|| status_badge(agent, palette)),
            )
            .child(agent_selector)
            .child({
                let agent_id = agent.config.id;
                if let Some(rename) = self
                    .conversation
                    .renaming
                    .as_ref()
                    .filter(|rename| rename.agent_id == agent_id)
                {
                    div()
                        .id(("session-title-input", agent_id))
                        .w(px(240.))
                        .min_w(px(0.))
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(Input::new(&rename.input))
                } else {
                    div()
                        .id(("session-title", agent_id))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(gpui_kit::rgba(0))
                        .min_w(px(0.))
                        .max_w(px(360.))
                        .truncate()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(palette.color(TEXT))
                        .cursor(gpui_kit::CursorStyle::IBeam)
                        .hover(move |style| {
                            style
                                .bg(palette.color(SURFACE))
                                .border_color(palette.color(BORDER))
                        })
                        .child(
                            agent
                                .config
                                .session_title()
                                .unwrap_or("Name session…")
                                .to_owned(),
                        )
                        .tooltip(|window, cx| Tooltip::new("Rename session").build(window, cx))
                        .on_click(self.pane_listener(cx, move |this, _, window, cx| {
                            this.open_rename_session(agent_id, window, cx);
                        }))
                }
            });
        let pane_id = self.pane_id;
        let agent_id = agent.config.id;
        let menu_view = cx.entity().clone();
        let session_menu = Button::new(format!("session-menu-{}", agent.config.id))
            .ghost()
            .compact()
            .icon(IconName::Ellipsis)
            .accessibility_label("Session and pane actions")
            .tooltip("Session and pane")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let rename_view = menu_view.clone();
                let reset_view = menu_view.clone();
                let agent_view = menu_view.clone();
                let archive_view = menu_view.clone();
                let sign_in_view = menu_view.clone();
                let menu = menu
                    .when(local_claude, |menu| {
                        menu.item(
                            PopupMenuItem::new("Sign in to Claude…")
                                .icon(IconName::LogIn)
                                .disabled(!can_sign_in)
                                .on_click(move |_, _, cx| {
                                    sign_in_view.update(cx, |this, cx| {
                                        if this.activate_session_pane(pane_id, agent_id, cx) {
                                            this.sign_in_to_claude(project_index, agent_index, cx);
                                        }
                                    });
                                }),
                        )
                    })
                    .item(
                        PopupMenuItem::new("Rename session…")
                            .icon(IconName::Pencil)
                            .on_click(move |_, window, cx| {
                                rename_view.update(cx, |this, cx| {
                                    if !this.activate_session_pane(pane_id, agent_id, cx) {
                                        return;
                                    }
                                    this.open_rename_session(agent_id, window, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Reset context")
                            .icon(IconName::RotateCcw)
                            .disabled(!can_reset)
                            .on_click(move |_, _, cx| {
                                reset_view.update(cx, |this, cx| {
                                    if !this.activate_session_pane(pane_id, agent_id, cx) {
                                        return;
                                    }
                                    this.reset_context(project_index, agent_index, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("New session with another agent…")
                            .icon(IconName::MessageSquarePlus)
                            .on_click(move |_, window, cx| {
                                agent_view.update(cx, |this, cx| {
                                    if !this.activate_session_pane(pane_id, agent_id, cx) {
                                        return;
                                    }
                                    this.open_picker(
                                        PickerStep::Agents { project_index },
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Archive session")
                            .icon(IconName::Inbox)
                            .on_click(move |_, window, cx| {
                                archive_view.update(cx, |this, cx| {
                                    if !this.activate_session_pane(pane_id, agent_id, cx) {
                                        return;
                                    }
                                    this.set_archived(project_index, agent_index, true, window, cx);
                                });
                            }),
                    )
                    .min_w(px(220.));
                let menu = menu.item(PopupMenuItem::separator());
                let menu = if menu_view.read(cx).advance.enabled {
                    Self::advance_menu_items(menu, pane_id, agent_id, None, &menu_view, cx)
                } else {
                    menu
                };
                Self::pane_menu_items(menu, pane_id, &menu_view, window, cx)
            });
        let reported = self.session_pull_requests(agent);
        let pr_count = reported.len();
        let project_controls = div()
            .flex()
            .flex_1()
            .when(compact_header, |controls| controls.flex_none().w_full())
            .min_w(px(0.))
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                div()
                    .id("project-path")
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(palette.color(MUTED))
                    .cursor_pointer()
                    .hover(|style| style.text_color(palette.color(TEXT)))
                    .child(project.resolved_marker().render_icon(true, palette))
                    .child(div().min_w_0().truncate().child(location.clone()))
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("Change folder: {location}")).build(window, cx)
                    })
                    .on_click(self.pane_listener(cx, move |this, _, window, cx| {
                        this.open_change_folder(
                            SessionLocation {
                                project_index,
                                agent_index,
                            },
                            window,
                            cx,
                        );
                    })),
            )
            .child(
                div()
                    .id("open-diff")
                    .flex_shrink_0()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(palette.color(BORDER))
                    .text_sm()
                    .text_color(palette.color(if has_diff { TEXT } else { MUTED }))
                    .when(has_diff, |button| {
                        button
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.color(HOVER)))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(Icon::new(IconName::GitCompareArrows).size(rems(0.875)))
                            .child(if has_diff && diff_shown {
                                "Hide diff"
                            } else {
                                "Diff"
                            })
                            .when(has_diff, |element| {
                                element
                                    .child(
                                        div()
                                            .text_color(palette.color(diff_view::ADDED_TEXT))
                                            .child(format!("+{added}")),
                                    )
                                    .child(
                                        div()
                                            .text_color(palette.color(diff_view::REMOVED_TEXT))
                                            .child(format!("-{removed}")),
                                    )
                            }),
                    )
                    .when(has_diff, |button| {
                        button
                            .tooltip(|window, cx| {
                                Tooltip::new("Toggle diff")
                                    .action(&ToggleDiff, None)
                                    .build(window, cx)
                            })
                            .on_click(self.pane_listener(cx, move |this, _, _, cx| {
                                if diff_shown && this.diff.visible {
                                    this.close_diff();
                                    cx.notify();
                                } else {
                                    this.open_diff(project_index, cx);
                                }
                            }))
                    }),
            )
            .when(pr_count > 0, |controls| {
                controls.child(
                    Button::new(("session-reported-prs", agent_id))
                        .ghost()
                        .compact()
                        .small()
                        .flex_shrink_0()
                        .label(format!("PRs ({pr_count})"))
                        .tooltip("Pull requests linked by the agent in this session")
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            pull_request_menu(menu, &reported)
                        }),
                )
            })
            .child(session_menu)
            .child(self.pane_close_button(cx));
        chat = chat.child(
            div()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(palette.color(BORDER))
                .flex()
                .items_center()
                .gap_3()
                .when(compact_header, |header| {
                    header.flex_col().items_stretch().gap_1()
                })
                .child(agent_controls)
                .child(project_controls),
        );
        let pane_id = self.pane_id;
        let agent_id = agent.config.id;
        let view = cx.entity().clone();
        let rows = self.conversation.chat_rows.clone();
        let history = gpui_kit::list(
            self.conversation.chat_list.clone(),
            move |index, window, cx| {
                view.update(cx, |this, cx| {
                    this.with_pane(pane_id, cx, |this, cx| {
                        let Some(session) = this.session_location(agent_id) else {
                            return div().into_any_element();
                        };
                        if this.view.displayed_session() != Some(session) {
                            return div().into_any_element();
                        }
                        let project_index = session.project_index;
                        let agent_index = session.agent_index;
                        let agent = &this.projects[project_index].agents[agent_index];
                        this.render_chat_row(
                            agent,
                            project_index,
                            agent_index,
                            rows[index].kind,
                            window,
                            cx,
                        )
                        // GPUI excludes list padding from the scrollbar's range.
                        // Keep the edge spacing in the measured rows instead.
                        .when(index == 0, |row| row.pt_4())
                        .when(index + 1 == rows.len(), |row| row.pb_6())
                        .into_any_element()
                    })
                    .unwrap_or_else(|| div().into_any_element())
                })
            },
        )
        .w_full()
        .h_full();
        chat = chat.child(
            div()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .relative()
                .child(div().id("chat-scroll").size_full().px_4().child(history))
                .child(
                    div().absolute().inset_0().child(
                        Scrollbar::vertical(&self.conversation.chat_list)
                            .id("chat-scrollbar")
                            .viewport_from_layout()
                            .styles(|styles| {
                                styles
                                    .track(|track| {
                                        track
                                            .bg(gpui_kit::transparent_black())
                                            .border_color(gpui_kit::transparent_black())
                                    })
                                    .thumb(|thumb| thumb.bg(rgb(ACCENT)))
                                    .thumb_hover(|thumb| thumb.bg(rgb(ACCENT)))
                                    .thumb_active(|thumb| thumb.bg(rgb(ACCENT)))
                            }),
                    ),
                )
                .when(
                    !self.conversation.chat_list.is_following_tail(),
                    |history| {
                        history.child(
                            div().absolute().bottom_3().right_6().child(
                                Button::new("jump-to-bottom")
                                    .icon(IconName::ChevronDown)
                                    .rounded(px(100.))
                                    .tooltip("Jump to bottom")
                                    .on_click(self.pane_listener(cx, |this, _, _, cx| {
                                        this.conversation
                                            .chat_list
                                            .set_follow_mode(gpui_kit::FollowMode::Tail);
                                        cx.notify();
                                    })),
                            ),
                        )
                    },
                ),
        );
        if agent.auth_required || agent.login.is_some() {
            let signing_in = agent.login.is_some();
            let remote = project.ssh_host.is_some();
            let login_url = agent.login.as_ref().and_then(|login| login.url.clone());
            chat = chat.child(
                div()
                    .w_full()
                    .px_4()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new(("claude-sign-in", agent_id))
                            .label(if signing_in {
                                "Waiting for browser sign-in…"
                            } else {
                                "Sign in to Claude"
                            })
                            .disabled(signing_in || remote || agent.active_work)
                            .tooltip(if remote {
                                "Sign in on the SSH host with claude auth login"
                            } else {
                                "Sign in to your Claude subscription in the browser"
                            })
                            .on_click(self.pane_listener(cx, move |this, _, _, cx| {
                                this.sign_in_to_claude(project_index, agent_index, cx);
                            })),
                    )
                    .when_some(login_url, |row, url| {
                        row.child(
                            Button::new(("claude-open-login", agent_id))
                                .ghost()
                                .label("Open sign-in page")
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    })
                    .when(signing_in, |row| {
                        row.child(
                            Button::new(("claude-cancel-login", agent_id))
                                .ghost()
                                .label("Cancel")
                                .on_click(self.pane_listener(cx, move |this, _, _, cx| {
                                    this.projects[project_index].agents[agent_index].login = None;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        let file_results = self.file_results(cx);
        if self.file_mention_active(cx) {
            let mut menu = div()
                .w_full()
                .max_w(px(CHAT_COLUMN_WIDTH))
                .mb_1()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(palette.color(BORDER))
                .bg(palette.color(SURFACE))
                .flex()
                .flex_col();
            if file_results.is_empty() {
                menu = menu.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(palette.color(MUTED))
                        .child(
                            if self
                                .conversation
                                .file_search
                                .as_ref()
                                .is_some_and(FileSearch::loading)
                            {
                                "Looking for files…"
                            } else {
                                "No matching files"
                            },
                        ),
                );
            }
            for (index, file) in file_results.into_iter().enumerate() {
                let name = file.clone();
                menu = menu.child(
                    div()
                        .id(("file-mention", index))
                        .cursor_pointer()
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .when(index == self.conversation.file_selection, |row| {
                            row.bg(palette.color(SELECTED))
                        })
                        .hover(|style| style.bg(palette.color(SELECTED)))
                        .child(
                            Icon::new(if file.ends_with('/') {
                                IconName::Folder
                            } else {
                                IconName::File
                            })
                            .size(px(16.))
                            .text_color(palette.color(ACCENT)),
                        )
                        .child(div().min_w(px(0.)).truncate().text_sm().child(name))
                        .on_click(self.pane_listener(cx, move |this, _, window, cx| {
                            this.complete_file(&file, window, cx);
                        })),
                );
            }
            chat = chat.child(div().px_4().flex().justify_center().child(menu));
        }
        let slash_commands = self.slash_results(cx);
        if !slash_commands.is_empty() {
            let mut menu = div()
                .w_full()
                .max_w(px(CHAT_COLUMN_WIDTH))
                .mb_1()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(palette.color(BORDER))
                .bg(palette.color(SURFACE))
                .flex()
                .flex_col();
            for (index, command) in slash_commands.into_iter().enumerate() {
                let selected = index == self.conversation.slash_selection;
                let name = format!("/{}", command.name);
                let description = command.description.clone();
                let hint = command.input_hint().map(str::to_owned);
                menu = menu.child(
                    div()
                        .id(("slash-command", index))
                        .cursor_pointer()
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .when(selected, |row| row.bg(palette.color(SELECTED)))
                        .hover(|style| style.bg(palette.color(SELECTED)))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_sm()
                                .text_color(palette.color(ACCENT))
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_xs()
                                .text_color(palette.color(MUTED))
                                .child(description),
                        )
                        .when_some(hint, |row, hint| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(palette.color(MUTED))
                                    .child(hint),
                            )
                        })
                        .on_click(self.pane_listener(cx, move |this, _, window, cx| {
                            this.complete_slash_command(command.clone(), window, cx);
                        })),
                );
            }
            chat = chat.child(div().px_4().flex().justify_center().child(menu));
        }
        let shell_mode = self.conversation.composer.read(cx).value().starts_with('!');
        let agent_id = agent.config.id;
        let draft_images = self
            .draft_images
            .get(&agent_id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let draft_files = self
            .draft_files
            .get(&agent_id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let recording = self
            .voice_recording
            .as_ref()
            .filter(|recording| recording.agent_id == agent_id);
        let is_recording = recording.is_some();
        let stopping_recording = recording.is_some_and(|recording| recording.stopping);
        let voice_label = if stopping_recording {
            "Finishing recording…".to_string()
        } else if let Some(recording) = recording {
            format!("Stop ({}s)", recording.displayed_seconds)
        } else {
            "Record".to_string()
        };
        let voice_control = Button::new(("record-voice", agent_id))
            .ghost()
            .xsmall()
            .label(voice_label)
            .icon(Icon::empty().path(if is_recording {
                "icons/circle-stop.svg"
            } else {
                "icons/mic.svg"
            }))
            .selected(is_recording)
            .disabled(
                stopping_recording
                    || (!is_recording
                        && (!agent.accepts_audio
                            || agent.protocol.is_none()
                            || agent.status == Status::Error
                            || self.voice_recording.is_some())),
            )
            .on_click(self.pane_listener(cx, |this, _, _, cx| this.toggle_voice_recording(cx)));
        let audio_support_link = if agent.accepts_audio {
            None
        } else {
            match known_agent(&agent.config.command) {
                Some(KnownAgent::Codex) => Some((
                    "Codex ACP PR #339",
                    "https://github.com/agentclientprotocol/codex-acp/pull/339",
                )),
                Some(KnownAgent::Claude) => Some((
                    "Claude ACP issue #547",
                    "https://github.com/agentclientprotocol/claude-agent-acp/issues/547",
                )),
                _ => None,
            }
        };
        let accepts_audio = agent.accepts_audio;
        let voice_control = div()
            .id(("record-voice-hover", agent_id))
            .child(voice_control)
            .map(|control| {
                if let Some((label, url)) = audio_support_link {
                    control.hoverable_tooltip(move |window, cx| {
                        Tooltip::element(move |_, _| {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child("This agent does not advertise audio support")
                                .child(
                                    Button::new("audio-support-link")
                                        .ghost()
                                        .xsmall()
                                        .label(label)
                                        .on_click(move |_, _, cx| cx.open_url(url)),
                                )
                        })
                        .build(window, cx)
                    })
                } else {
                    control.tooltip(move |window, cx| {
                        Tooltip::new(if accepts_audio {
                            "Record a voice message for the agent"
                        } else {
                            "This agent does not advertise audio support"
                        })
                        .build(window, cx)
                    })
                }
            });
        let send_tooltip = format!("Send ({})", self.shortcut_label(Shortcut::Send));
        let can_send = !is_recording
            && !agent.auth_required
            && agent.login.is_none()
            && (!draft_images.is_empty()
                || !draft_files.is_empty()
                || !self
                    .conversation
                    .composer
                    .read(cx)
                    .value()
                    .trim()
                    .is_empty());
        let focused = self
            .conversation
            .composer
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let action_button = if agent.active_work {
            let stopping = agent.cancel_requested;
            div()
                .id("stop-agent")
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(palette.color(BORDER))
                .bg(palette.color(SURFACE))
                .text_xs()
                .text_color(palette.color(if stopping { MUTED } else { TEXT }))
                .child(
                    div()
                        .size(px(8.))
                        .rounded_sm()
                        .bg(palette.color(if stopping { MUTED } else { TEXT })),
                )
                .child(if stopping { "Stopping…" } else { "Stop" })
                .tooltip(|window, cx| Tooltip::new("Stop agent (Esc)").build(window, cx))
                .when(!stopping, |button| {
                    button
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.color(HOVER)))
                        .on_click(self.pane_listener(cx, |this, _, _, cx| this.cancel_prompt(cx)))
                })
        } else {
            div()
                .id("send-prompt")
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(palette.color(if can_send { ACCENT_SURFACE } else { SURFACE }))
                .child(
                    Icon::new(IconName::ArrowUp)
                        .size(px(14.))
                        .text_color(palette.color(if can_send { TEXT } else { MUTED })),
                )
                .tooltip(move |window, cx| Tooltip::new(send_tooltip.clone()).build(window, cx))
                .when(can_send, |button| {
                    button
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.color(SELECTED)))
                        .on_click(
                            self.pane_listener(cx, |this, _, window, cx| {
                                this.send_prompt(window, cx)
                            }),
                        )
                })
        };
        let workspace = cx.entity().downgrade();
        let attachments = (!draft_images.is_empty() || !draft_files.is_empty()).then(|| {
            AttachmentGroup::new(("composer-images", agent_id))
                .children(draft_images.iter().enumerate().map(|(index, image)| {
                    Attachment::new()
                        .id(("composer-image", index))
                        .axis(gpui_kit::Axis::Vertical)
                        .media(AttachmentMedia::new().src(self.images.path(image)))
                        .on_remove(self.pane_listener(cx, move |this, _, window, cx| {
                            this.remove_draft_image(agent_id, index, window, cx);
                        }))
                }))
                .children(draft_files.iter().enumerate().map(|(index, file)| {
                    Attachment::new()
                        .id(("composer-file", index))
                        .tooltip(
                            file.audio
                                .as_ref()
                                .map(|audio| audio.mime_type.clone())
                                .unwrap_or_else(|| file.uri.clone()),
                        )
                        .media(AttachmentMedia::new().child(if file.audio.is_some() {
                            Icon::empty().path("icons/mic.svg")
                        } else {
                            Icon::new(IconName::File)
                        }))
                        .content(
                            AttachmentContent::new().title(AttachmentTitle::new(file.name.clone())),
                        )
                        .on_remove(self.pane_listener(cx, move |this, _, window, cx| {
                            this.remove_draft_file(agent_id, index, window, cx);
                        }))
                }))
        });
        // Match the sidebar fill even when focus moves to another control.
        let pane_color = self.pane_color(pane_id);
        let background = match pane_color {
            Some(color) => palette.pane_highlight(color),
            None if self.theme_choice == crate::appearance::Choice::Agentaps => {
                palette.color(SIDEBAR)
            }
            None => palette.input,
        };
        let border = match pane_color {
            Some(color) => palette.project_color(color).opacity(if focused {
                1.
            } else if self.pane_layout.focused == pane_id {
                0.75
            } else {
                0.3
            }),
            None => palette.color(if focused { ACCENT } else { BORDER }),
        };
        let composer = div()
            .w_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap_1()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(background)
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_color(palette.color(ACCENT))
            })
            .on_drop(
                self.pane_listener(cx, |this, paths: &ExternalPaths, window, cx| {
                    this.drop_paths(paths, window, cx);
                }),
            )
            .children(attachments.map(|attachments| div().px_2().pt_2().child(attachments)))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pr_1p5()
                    .py_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .relative()
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .child(
                                Textarea::new(&self.conversation.composer)
                                    .appearance(false)
                                    .when(shell_mode, |textarea| textarea.pr(px(48.)))
                                    .on_paste(move |item, window, cx| {
                                        workspace
                                            .update(cx, |this, cx| {
                                                if !this
                                                    .activate_session_pane(pane_id, agent_id, cx)
                                                {
                                                    return false;
                                                }
                                                this.paste_images(item, window, cx)
                                            })
                                            .unwrap_or(false)
                                    }),
                            )
                            .when(shell_mode, |element| {
                                element.child(
                                    div()
                                        .absolute()
                                        .right(px(12.))
                                        .bottom(px(6.))
                                        .text_xs()
                                        .text_color(palette.color(MUTED))
                                        .child("shell"),
                                )
                            }),
                    )
                    .children(self.render_advance_action(agent, can_send, pane_width, cx))
                    .when(!self.advance.enabled || agent.active_work, |row| {
                        row.child(div().flex_shrink_0().child(action_button))
                    }),
            );
        let status = agent.active_work.then(|| {
            let label = if agent.cancel_requested {
                "Stopping"
            } else if agent.awaiting_response {
                "Waiting"
            } else {
                "Working"
            };
            div()
                .id("agent-work-status")
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .child(status_dot(Status::Working.color(), palette))
                .when(!compact_footer, |status| status.child(label))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        });
        #[cfg(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        ))]
        let terminal_control = Some(
            Button::new(("open-terminal", agent_id))
                .ghost()
                .compact()
                .icon(IconName::SquareTerminal)
                .selected(
                    self.terminals
                        .get(&agent_id)
                        .is_some_and(|terminal| terminal.open),
                )
                .toggled(
                    self.terminals
                        .get(&agent_id)
                        .is_some_and(|terminal| terminal.open),
                )
                .disabled(project.ssh_host.is_some())
                .tooltip(if project.ssh_host.is_some() {
                    "Terminal supports local projects".to_string()
                } else {
                    let action = if self
                        .terminals
                        .get(&agent_id)
                        .is_some_and(|terminal| terminal.open)
                    {
                        "Hide terminal, keeping its shell running"
                    } else {
                        "Open terminal"
                    };
                    format!(
                        "{action} ({})",
                        self.shortcut_label(Shortcut::ToggleTerminal)
                    )
                })
                .on_click(self.pane_listener(cx, move |this, _, window, cx| {
                    this.toggle_terminal(agent_id, window, cx);
                })),
        );
        #[cfg(not(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        )))]
        let terminal_control: Option<Button> = None;
        chat = chat.child(
            div().px_4().pb_3().flex().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(CHAT_COLUMN_WIDTH))
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(composer)
                    .child(
                        div()
                            .min_h(px(24.))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(palette.color(MUTED))
                            .child(self.render_attach_menu(project_index, agent_index, cx))
                            .child(voice_control)
                            .children(self.render_mode_select(
                                project_index,
                                agent_index,
                                compact_footer,
                                cx,
                            ))
                            .children(self.render_plan_toggle(
                                project_index,
                                agent_index,
                                compact_footer,
                                cx,
                            ))
                            .children(status)
                            .child(self.render_session_settings(
                                project_index,
                                agent_index,
                                compact_footer,
                                cx,
                            ))
                            .children(terminal_control),
                    ),
            ),
        );
        #[cfg(all(
            feature = "rio-terminal",
            any(target_os = "linux", target_os = "macos")
        ))]
        if let Some(terminal) = self.render_terminal(agent_id, cx) {
            chat = chat.child(terminal);
        }
        chat
    }

    /// The pane menu keeps these actions accessible even with an empty composer.
    fn advance_menu_items(
        menu: PopupMenu,
        pane: u64,
        id: u64,
        stay_label: Option<&'static str>,
        view: &Entity<Self>,
        cx: &App,
    ) -> PopupMenu {
        let item = |label: &'static str, action: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let view = view.clone();
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                view.update(cx, |this, cx| {
                    if this.activate_session_pane(pane, id, cx) {
                        action(this, window, cx);
                    }
                });
            })
        };
        let held = view.read(cx).advance.held.contains(&pane);
        let back = view
            .read(cx)
            .advance
            .previous
            .is_some_and(|(_, prev)| prev != id);
        menu.when_some(stay_label, |menu, label| {
            menu.item(item(label, |this, window, cx| {
                this.send_composer(false, window, cx);
                this.focus_session_input(window, cx);
            }))
        })
        .when(back, |menu| {
            menu.item(item("Previous session", Self::return_to_previous))
        })
        .item(
            item("Hold this pane", |this, window, cx| {
                this.toggle_hold(cx);
                this.focus_session_input(window, cx);
            })
            .checked(held),
        )
    }

    /// Share the send slot with Reviewed. Keep Stop available while queuing a reply.
    fn render_advance_action(
        &self,
        agent: &AgentView,
        can_send: bool,
        pane_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if !self.advance.enabled {
            return None;
        }
        let id = agent.config.id;
        let pane = self.pane_id;
        let held = self.advance.held.contains(&pane);
        let queue = agent.active_work;
        let review = agent.reviewable() && !self.busy_editing(id, cx);
        let waiting = self.advance.waiting == Some(id);
        if !can_send && !review && !held && !waiting {
            return None;
        }

        let view = cx.entity().clone();
        let menu = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            let stay =
                (can_send && !held).then_some(if queue { "Queue & stay" } else { "Send & stay" });
            Self::advance_menu_items(menu.min_w(px(174.)), pane, id, stay, &view, cx)
        };
        let action = if can_send {
            let verb = if queue { "Queue" } else { "Send" };
            let shortcut = self.shortcut_label(Shortcut::Send);
            let (label, tooltip) = if let Some(next) = self.advance_destination(cx) {
                let project = &self.projects[next.project_index];
                let config = &project.agents[next.agent_index].config;
                let name = project
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                let title = config.session_title().unwrap_or(&name);
                let target = if self
                    .view
                    .displayed_session()
                    .is_some_and(|s| s.project_index == next.project_index)
                {
                    title
                } else {
                    &name
                };
                (
                    format!("{verb}, then {target}"),
                    format!("{verb} here, then open {name} · {title} ({shortcut})"),
                )
            } else {
                (verb.to_owned(), format!("{verb} ({shortcut})"))
            };
            let palette = theme::palette(cx);
            Button::new(("send-advance", id))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(palette.color(ACCENT_SURFACE))
                        .foreground(palette.color(TEXT))
                        .hover(palette.color(SELECTED))
                        .active(palette.color(SELECTED)),
                )
                .label(label)
                .max_w(px((pane_width * if queue { 0.32 } else { 0.39 }).min(210.)))
                .tooltip(tooltip)
                .on_click(
                    self.pane_listener(cx, |this, _, window, cx| this.send_prompt(window, cx)),
                )
        } else if review {
            Button::new(("review-result", id))
                .ghost()
                .label("Reviewed")
                .tooltip("Mark reviewed without replying (Alt+R)")
                .on_click(self.pane_listener(cx, |this, _, window, cx| {
                    this.review_and_advance(window, cx)
                }))
        } else {
            let (label, tooltip) = if held {
                ("Held", "This pane is excluded from Auto-advance")
            } else {
                (
                    "Waiting…",
                    "Waiting for the next agent to finish or ask for input",
                )
            };
            return Some(
                Button::new(("advance-menu", id))
                    .ghost()
                    .small()
                    .compact()
                    .label(label)
                    .tooltip(tooltip)
                    .dropdown_caret(true)
                    .dropdown_menu_with_anchor(Anchor::BottomRight, menu)
                    .into_any_element(),
            );
        };
        Some(
            DropdownButton::new(("advance-action", id))
                .small()
                .button(
                    action
                        .compact()
                        .when(held, |button| button.icon(IconName::Pause)),
                )
                .menu_accessibility_label("Auto-advance options")
                .dropdown_menu_with_anchor(Anchor::BottomRight, menu)
                .into_any_element(),
        )
    }

    /// Actions that add content to the prompt, starting with files and images.
    fn render_attach_menu(
        &self,
        project_index: usize,
        agent_index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let agent = &self.projects[project_index].agents[agent_index];
        let connected = agent.protocol.is_some() && agent.status != Status::Error;
        let label = if agent.accepts_images {
            "Add file or image…"
        } else {
            "Add file…"
        };
        let pane_id = self.pane_id;
        let agent_id = agent.config.id;
        let view = cx.entity().clone();
        Button::new(format!("attach-menu-{}", agent.config.id))
            .ghost()
            .xsmall()
            .icon(IconName::Plus)
            .tooltip(if connected {
                "Add to prompt"
            } else {
                "Wait for the agent to connect"
            })
            .disabled(!connected)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                let view = view.clone();
                menu.item(PopupMenuItem::new(label).icon(IconName::File).on_click(
                    move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            if this.activate_session_pane(pane_id, agent_id, cx) {
                                this.choose_attachments(window, cx);
                            }
                        });
                    },
                ))
                .min_w(px(160.))
            })
    }

    /// The agent's session mode, shown at the bottom left of the composer
    /// with the agent's own mode names. Hidden when the agent reports none.
    fn render_mode_select(
        &self,
        project_index: usize,
        agent_index: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let agent = &self.projects[project_index].agents[agent_index];
        let option = agent.mode_option.as_ref()?;
        if agent.session_id.is_none() || agent.status == Status::Error || option.choices.is_empty()
        {
            return None;
        }
        let pending = agent.setting_pending();
        let choices = option.choices.clone();
        let current = option.current.clone();
        let pane_id = self.pane_id;
        let agent_id = agent.config.id;
        let view = cx.entity().clone();
        Some(
            Button::new(format!("mode-select-{}", agent.config.id))
                .ghost()
                .xsmall()
                .label(option.label())
                .max_w(px(if compact { 64. } else { 140. }))
                .icon(IconName::ChevronDown)
                .tooltip(format!("Mode: {}", option.label()))
                .disabled(pending)
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                    for choice in &choices {
                        let value = choice.value.clone();
                        let view = view.clone();
                        menu = menu.item(
                            PopupMenuItem::new(choice.label.clone())
                                .checked(choice.value == current)
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if !this.activate_session_pane(pane_id, agent_id, cx) {
                                            return;
                                        }
                                        this.select_config_option(
                                            project_index,
                                            agent_index,
                                            ConfigOptionKind::Mode,
                                            value.clone(),
                                            cx,
                                        );
                                    });
                                }),
                        );
                    }
                    menu.min_w(px(160.)).max_h(px(320.)).scrollable(true)
                }),
        )
    }

    /// Switches planning on and off for agents that report it as a
    /// collaboration mode, such as Codex. A small switch shows the state:
    /// muted and empty when off, accent and filled when on.
    fn render_plan_toggle(
        &self,
        project_index: usize,
        agent_index: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let palette = theme::palette(cx);
        let agent = &self.projects[project_index].agents[agent_index];
        if agent.session_id.is_none() || agent.status == Status::Error {
            return None;
        }
        let plan = agent.plan_toggle()?;
        let active = plan.active;
        let pending = agent.setting_pending();
        let track = div()
            .w(px(20.))
            .h(px(12.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(2.))
            .rounded_full()
            .border_1()
            .map(|track| {
                if active {
                    track
                        .justify_end()
                        .bg(palette.color(ACCENT))
                        .border_color(palette.color(ACCENT))
                } else {
                    track.justify_start().border_color(palette.color(MUTED))
                }
            })
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .bg(palette.color(if active { BG } else { MUTED })),
            );
        let pane_id = self.pane_id;
        let agent_id = agent.config.id;
        let view = cx.entity().clone();
        // Assistive technology hears "Plan, switch" with its on/off state.
        Some(
            gpui_kit::base::Switch::new(("plan-toggle", agent.config.id as usize))
                .checked(active)
                .disabled(pending)
                .accessibility_label("Plan")
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .px_1()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .text_color(palette.color(if active { ACCENT } else { MUTED }))
                .child(track)
                .when(!compact, |toggle| toggle.child("Plan"))
                .tooltip(|window, cx| Tooltip::new("Plan mode").build(window, cx))
                .map(|toggle| {
                    if pending {
                        toggle.opacity(0.5)
                    } else {
                        toggle.cursor_pointer().hover(|style| {
                            style
                                .bg(palette.color(HOVER))
                                .text_color(palette.color(if active { ACCENT } else { TEXT }))
                        })
                    }
                })
                .on_change(move |_, event, window, cx| {
                    let value = plan.next.clone();
                    view.update(cx, |this, cx| {
                        if !this.activate_session_pane(pane_id, agent_id, cx) {
                            return;
                        }
                        this.select_config_option(
                            project_index,
                            agent_index,
                            ConfigOptionKind::Collaboration,
                            value,
                            cx,
                        );
                        // A mouse click returns to typing; keyboard users keep
                        // their place in the tab order.
                        if !event.is_keyboard() {
                            this.conversation
                                .composer
                                .update(cx, |input, cx| input.focus(window, cx));
                        }
                    });
                }),
        )
    }

    fn render_quota(agent: &AgentView, palette: theme::Palette) -> Option<gpui_kit::Stateful<Div>> {
        let pools = &agent.quota.as_ref()?.pools;
        let remaining = pools.iter().find_map(|pool| {
            pool.meters
                .iter()
                .filter_map(|meter| meter.remaining_percent())
                .min_by(f64::total_cmp)
        })?;
        let percent_left = |remaining: f64| {
            if remaining > 0. && remaining < 1. {
                "<1% left".to_owned()
            } else {
                format!("{:.0}% left", remaining.floor())
            }
        };
        let (status_color, status_label) = status_badge_details(agent);
        let gauge_color = if agent.has_sidebar_status() {
            status_color
        } else {
            MUTED
        };
        let mut details = format!("{} account quota · {status_label}", agent.name);
        for pool in pools {
            let pool_label = pool.label.as_deref().unwrap_or(&pool.pool_id);
            for meter in &pool.meters {
                let Some(remaining) = meter.remaining_percent() else {
                    continue;
                };
                let meter_label = meter.label.as_deref().unwrap_or(&meter.meter_id);
                details.push_str(&format!(
                    "\n{pool_label} · {meter_label} · {}",
                    percent_left(remaining)
                ));
                if let Some(reset) = &meter.resets_at {
                    let reset = reset.replace('T', " ").replace('Z', " UTC");
                    details.push_str(&format!(" · Resets {reset}"));
                }
            }
        }
        Some(
            div()
                .id(("account-quota", agent.config.id))
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .px_1()
                .text_xs()
                .text_color(palette.color(MUTED))
                .whitespace_nowrap()
                .child(
                    Icon::new(gpui_kit::assets::IconName::Gauge)
                        .size(px(14.))
                        .text_color(palette.color(gauge_color)),
                )
                .child(percent_left(remaining))
                .tooltip(move |window, cx| Tooltip::new(details.clone()).build(window, cx)),
        )
    }

    /// Model, effort and context controls shown under the composer.
    fn render_session_settings(
        &self,
        project_index: usize,
        agent_index: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = theme::palette(cx);
        let agent = &self.projects[project_index].agents[agent_index];
        let selectable = agent.session_id.is_some() && agent.status != Status::Error;
        let pending = agent.setting_pending();
        let mut row = div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .justify_end()
            .gap_1();
        if let Some(model) = agent.model.as_ref() {
            row = match &agent.model_option {
                Some(option) if selectable && !option.choices.is_empty() => {
                    let choices = option.choices.clone();
                    let current = option.current.clone();
                    let pane_id = self.pane_id;
                    let agent_id = agent.config.id;
                    let view = cx.entity().clone();
                    row.child(
                        Button::new(format!("model-select-{}", agent.config.id))
                            .ghost()
                            .xsmall()
                            .label(model.clone())
                            .min_w(px(0.))
                            .max_w(px(if compact { 100. } else { 200. }))
                            .flex_shrink(1.)
                            .icon(IconName::ChevronDown)
                            .tooltip(format!("Model: {model}"))
                            .disabled(pending)
                            .dropdown_menu_with_anchor(
                                Anchor::BottomLeft,
                                move |mut menu, _, _| {
                                    for choice in &choices {
                                        let value = choice.value.clone();
                                        let view = view.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(choice.label.clone())
                                                .checked(choice.value == current)
                                                .on_click(move |_, _, cx| {
                                                    view.update(cx, |this, cx| {
                                                        if !this.activate_session_pane(
                                                            pane_id, agent_id, cx,
                                                        ) {
                                                            return;
                                                        }
                                                        this.select_config_option(
                                                            project_index,
                                                            agent_index,
                                                            ConfigOptionKind::Model,
                                                            value.clone(),
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        );
                                    }
                                    menu.min_w(px(180.)).max_h(px(320.)).scrollable(true)
                                },
                            ),
                    )
                }
                _ => row.child(
                    div()
                        .min_w(px(0.))
                        .max_w(px(200.))
                        .px_1()
                        .truncate()
                        .child(model.clone()),
                ),
            };
        }
        if let Some(option) = agent.effort_option.as_ref()
            && selectable
            && !option.choices.is_empty()
        {
            let choices = option.choices.clone();
            let current = option.current.clone();
            let pane_id = self.pane_id;
            let agent_id = agent.config.id;
            let view = cx.entity().clone();
            row = row.child(
                Button::new(format!("effort-select-{}", agent.config.id))
                    .ghost()
                    .xsmall()
                    .label(option.label())
                    .max_w(px(if compact { 48. } else { 80. }))
                    .icon(IconName::ChevronDown)
                    .tooltip(format!("Reasoning effort: {}", option.label()))
                    .disabled(pending)
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                        for choice in &choices {
                            let value = choice.value.clone();
                            let view = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(choice.label.clone())
                                    .checked(choice.value == current)
                                    .on_click(move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            if !this.activate_session_pane(pane_id, agent_id, cx) {
                                                return;
                                            }
                                            this.select_config_option(
                                                project_index,
                                                agent_index,
                                                ConfigOptionKind::Effort,
                                                value.clone(),
                                                cx,
                                            );
                                        });
                                    }),
                            );
                        }
                        menu.min_w(px(140.)).max_h(px(320.)).scrollable(true)
                    }),
            );
        }
        let context = agent.context.filter(|&(_, size)| size > 0);
        let supports_compaction = agent.supports_compaction();
        if context.is_some() || supports_compaction {
            let percent = context
                .map(|(used, size)| ((used as f64 / size as f64) * 100.).clamp(0., 100.) as f32);
            let label = percent.map_or_else(
                || "Context".to_owned(),
                |percent| format!("{}%", percent.floor() as u32),
            );
            let progress = percent.filter(|_| !compact).map(|percent| {
                let color = if percent >= 85. {
                    STATUS_ERROR
                } else if percent >= 60. {
                    STATUS_WORKING
                } else {
                    STATUS_DONE
                };
                Progress::new(format!("context-progress-{}", agent.config.id))
                    .value(percent)
                    .color(palette.color(color))
                    .accessibility_label("Context usage")
                    .w(px(48.))
                    .h(px(6.))
            });
            let usage = context.map_or_else(
                || "Context usage unavailable".to_owned(),
                |(used, size)| {
                    format!(
                        "{} of {} tokens used",
                        compact_tokens(used),
                        compact_tokens(size)
                    )
                },
            );
            let can_reset = context.is_some_and(|(used, _)| used > 0)
                && !agent.active_work
                && !agent.setting_pending()
                && agent.status != Status::Connecting;
            let can_compact = agent.can_compact_context();
            let pane_id = self.pane_id;
            let agent_id = agent.config.id;
            let view = cx.entity().clone();
            row = row.child(
                Button::new(format!("context-{}", agent.config.id))
                    .ghost()
                    .xsmall()
                    .tooltip(usage.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(label)
                            .children(progress),
                    )
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                        let reset_view = view.clone();
                        menu.item(
                            PopupMenuItem::new(usage.clone())
                                .icon(IconName::Gauge)
                                .disabled(true),
                        )
                        .when(supports_compaction, |menu| {
                            let view = view.clone();
                            menu.item(
                                PopupMenuItem::new("Compact context")
                                    .icon(IconName::Minimize)
                                    .disabled(!can_compact)
                                    .on_click(move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            if this.activate_session_pane(pane_id, agent_id, cx) {
                                                this.compact_context(cx);
                                            }
                                        });
                                    }),
                            )
                        })
                        .item(
                            PopupMenuItem::new("Reset context")
                                .icon(IconName::RotateCcw)
                                .disabled(!can_reset)
                                .on_click(move |_, _, cx| {
                                    reset_view.update(cx, |this, cx| {
                                        if !this.activate_session_pane(pane_id, agent_id, cx) {
                                            return;
                                        }
                                        this.reset_context(project_index, agent_index, cx);
                                    });
                                }),
                        )
                        .min_w(px(200.))
                    }),
            );
        }
        row
    }
}
