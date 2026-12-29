use super::*;
#[cfg(test)]
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu};
use gpui_kit::{linear_color_stop, linear_gradient};

fn project_menu(
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
    view: &Entity<Workspace>,
    project_index: usize,
) -> PopupMenu {
    let project = &view.read(cx).projects[project_index];
    let current = project.marker;
    let automatic = project.automatic_marker();
    let palette = theme::palette(cx);
    let view = view.clone();
    let option = move |label: &'static str, marker: MarkerOverrides| {
        let view = view.clone();
        PopupMenuItem::new(label)
            .icon(marker.resolve(automatic).render_icon(false, palette))
            .checked(marker == current)
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.projects[project_index].marker = marker;
                    this.persist();
                    cx.notify();
                });
            })
    };
    let color_option = option.clone();
    color_submenu(menu, "Project color", window, cx, move |label, color| {
        color_option(label, MarkerOverrides { color, ..current })
    })
    .submenu_with_icon(
        Some(current.resolve(automatic).render_icon(false, palette)),
        "Project icon",
        window,
        cx,
        move |menu, _, _| {
            let choice = |label, icon| option(label, MarkerOverrides { icon, ..current });
            let mut menu = menu
                .scrollable(true)
                .check_side(gpui_kit::component::Side::Right)
                .item(choice("Automatic", None))
                .separator();
            for icon in ProjectIcon::ALL {
                menu = menu.item(choice(icon.symbol(false).0, Some(icon)));
            }
            menu
        },
    )
}

fn sidebar_row() -> Div {
    div()
        .relative()
        .flex()
        .items_center()
        .gap_1()
        .ml(rems(-0.5))
        .pl_0()
        .pr_1()
        .py(rems(0.125))
        .min_h(rems(1.5))
        .line_height(rems(1.125))
        .rounded_md()
}

fn sidebar_action(palette: theme::Palette, selected: bool) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(rems(1.375))
        .rounded_sm()
        .cursor_pointer()
        .when(selected, |action| action.bg(palette.color(SELECTED)))
        .text_color(palette.color(if selected { TEXT } else { MUTED }))
        .hover(move |style| {
            style
                .bg(palette.color(if selected { SELECTED } else { HOVER }))
                .text_color(palette.color(TEXT))
        })
}

fn sync_counts_badge(
    id: gpui_kit::ElementId,
    ahead: usize,
    behind: usize,
    palette: theme::Palette,
) -> impl IntoElement {
    let tooltip = match (ahead, behind) {
        (0, behind) => format!("{behind} behind upstream"),
        (ahead, 0) => format!("{ahead} ahead of upstream"),
        (ahead, behind) => format!(
            "{ahead} ahead, {behind} behind upstream. Resolve diverged commits in Git before syncing"
        ),
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .text_size(rems(0.6875))
        .line_height(rems(1.125))
        .when(ahead > 0, |counts| {
            counts.child(
                div()
                    .text_color(palette.color(crate::diff_view::ADDED_TEXT))
                    .child(format!("↑{ahead}")),
            )
        })
        .when(behind > 0, |counts| {
            counts.child(
                div()
                    .text_color(palette.color(crate::diff_view::REMOVED_TEXT))
                    .child(format!("↓{behind}")),
            )
        })
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
}

fn pull_request_badge(
    id: gpui_kit::ElementId,
    mut requests: Vec<SessionPullRequest>,
    palette: theme::Palette,
) -> impl IntoElement {
    let count = requests.len();
    if count == 1 {
        return pull_request_link(id, requests.remove(0), palette).into_any_element();
    }

    let tooltip = format!("{count} pull requests linked in this session");
    Button::new(id)
        .ghost()
        .compact()
        .small()
        .flex_shrink_0()
        .label(format!("{count} PRs"))
        .accessibility_label(tooltip.clone())
        .tooltip(tooltip)
        .dropdown_menu(move |menu, _, _| pull_request_menu(menu, &requests))
        .into_any_element()
}

fn pull_request_link(
    id: gpui_kit::ElementId,
    request: SessionPullRequest,
    palette: theme::Palette,
) -> impl IntoElement {
    let number = format!("#{}", request.number);
    let color = request.color;
    let tooltip = request.label;
    let url = request.url;
    let accessible_url = url.clone();
    let link = div()
        .id(id)
        .role(gpui_kit::accesskit::Role::Link)
        .aria_label(tooltip.clone())
        .focusable()
        .tab_stop(true)
        .focus_visible(move |style| style.bg(palette.color(SELECTED)).underline())
        .flex_shrink_0()
        .rounded_sm()
        .px_1()
        .text_size(rems(0.6875))
        .text_color(palette.color(color))
        .cursor_pointer()
        .hover(move |style| style.bg(palette.color(HOVER)).underline())
        .child(number)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_a11y_action(gpui_kit::AccessibleAction::Click, move |_, _, cx| {
            cx.open_url(&accessible_url);
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.open_url(&url);
        });
    #[cfg(test)]
    let link = link.test_support();
    link
}

fn refresh_pull_request_item(view: Entity<Workspace>, agent_id: u64) -> PopupMenuItem {
    PopupMenuItem::new("Refresh Pull Requests").on_click(move |_, window, cx| {
        view.update(cx, |this, _| {
            this.refresh_session_pull_requests(agent_id, window);
        });
    })
}

fn sync_action(counts: Option<(usize, usize)>) -> Option<crate::git_sync::SyncAction> {
    match counts {
        Some((ahead, 0)) if ahead > 0 => Some(crate::git_sync::SyncAction::Push),
        Some((0, behind)) if behind > 0 => Some(crate::git_sync::SyncAction::Pull),
        _ => None,
    }
}

impl Workspace {
    pub(super) fn render_show_sidebar(&self, cx: &mut Context<Self>) -> gpui_kit::Stateful<Div> {
        sidebar_action(theme::palette(cx), false)
            .id("show-sidebar")
            .size(rems(1.75))
            .child(Icon::new(IconName::PanelLeftOpen).size(px(14.)))
            .tooltip(|window, cx| {
                Tooltip::new("Show sidebar")
                    .action(&ToggleSidebar, None)
                    .build(window, cx)
            })
            .on_click(
                cx.listener(|this, _, window, cx| this.toggle_sidebar(&ToggleSidebar, window, cx)),
            )
    }

    fn render_sync_button(
        project_index: usize,
        action: Option<crate::git_sync::SyncAction>,
        busy: bool,
        id: gpui_kit::ElementId,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<Div> {
        let palette = theme::palette(cx);
        div()
            .id(id)
            .h(rems(1.375))
            .flex()
            .items_center()
            .flex_shrink_0()
            .rounded_sm()
            .bg(palette.color(HOVER))
            .px_1()
            .text_xs()
            .text_color(palette.color(TEXT))
            .when(action.is_some() && !busy, |button| button.cursor_pointer())
            .child(if busy {
                "Syncing…"
            } else {
                match action {
                    Some(crate::git_sync::SyncAction::Push) => "Push",
                    Some(crate::git_sync::SyncAction::Pull) => "Pull",
                    None => "Diverged",
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(action.filter(|_| !busy), |button, action| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.start_git_sync(project_index, action, cx);
                }))
            })
    }

    pub(super) fn render_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let nested_sidebar = self.nested_sidebar;
        let colored_panes = self.pane_color(self.pane_layout.focused).is_some();
        let session_query = self.sidebar_search.read(cx).value().trim().to_owned();
        let searching = self.sidebar_search_origin.is_some();
        let archive_view = matches!(self.view, WorkspaceView::Archive { .. });
        let active_only = !archive_view && self.sidebar_active_only;
        let new_session_view = matches!(
            self.view,
            WorkspaceView::NewSession {
                step: PickerStep::Folders
                    | PickerStep::Agents { .. }
                    | PickerStep::ChangeFolder { .. },
                ..
            }
        );
        let mut visible_sessions = 0;
        let row_gap = rems(0.125);
        let mut project_list = div().flex().flex_col().gap(row_gap);
        let mut session_rows: HashMap<usize, Vec<gpui_kit::AnyElement>> = HashMap::new();
        let mut projects_with_sessions = HashSet::new();
        let archived_count = self
            .projects
            .iter()
            .flat_map(|project| &project.agents)
            .filter(|agent| agent.config.archived)
            .count();
        for (index, location) in self.sidebar_results(&session_query).into_iter().enumerate() {
            let SessionLocation {
                project_index,
                agent_index,
            } = location;
            let project = &self.projects[project_index];
            let agent = &project.agents[agent_index];
            let archived = agent.config.archived;
            let name = agent
                .config
                .session_title()
                .unwrap_or(&agent.name)
                .to_owned();
            visible_sessions += 1;
            projects_with_sessions.insert(project_index);
            let open_pane = self.session_pane(location);
            let pane_color = open_pane.and_then(|id| self.pane_color(id));
            let active = open_pane == Some(self.pane_layout.focused);
            let open = open_pane.is_some();
            let selected = if searching {
                index == self.sidebar_selection
            } else {
                active && self.view.highlighted_session() == Some(location)
            };
            let row_color = if let Some(color) = pane_color {
                palette.pane_highlight(color)
            } else if selected {
                palette.color(SELECTED)
            } else if open {
                palette.color(SURFACE)
            } else {
                palette.color(SIDEBAR)
            };
            let agent_id = agent.config.id;
            let order_index = self
                .sidebar_order
                .iter()
                .position(|id| *id == agent_id)
                .unwrap_or(usize::MAX);
            let row_group = format!("agent-row-{agent_id}");
            let pending = agent.pending_request_count();
            let show_agent_status = agent.has_sidebar_status();
            let has_pull_requests = !agent.config.pull_requests.is_empty();
            let sync_counts = project
                .sync_counts
                .filter(|(ahead, behind)| *ahead > 0 || *behind > 0);
            let show_sync_button = !nested_sidebar
                && sync_counts.is_some()
                && !project.agents.iter().any(|agent| agent.active_work);
            let sync_busy = self
                .sync
                .in_progress
                .contains(&(project.path.clone(), project.ssh_host.clone()));
            let row = sidebar_row()
                .id(("agent", agent_id))
                .group(row_group.clone())
                .when(colored_panes, |row| row.ml_0().pl_1p5())
                .pr(rems(1.875))
                .cursor_pointer()
                .when(!archived, |element| element.cursor_move())
                .bg(row_color)
                .when_some(pane_color, |row, color| {
                    // Draw inside the row so focus changes never move the label.
                    let outline = palette.project_color(color);
                    row.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_md()
                            .border_1()
                            .border_color(outline.opacity(if selected { 1. } else { 0. }))
                            .when(!selected, |border| {
                                border.group_hover(row_group.clone(), |style| {
                                    style.border_color(outline.opacity(0.4))
                                })
                            }),
                    )
                })
                .hover(|style| {
                    let style = style.bg(if selected || pane_color.is_some() {
                        row_color
                    } else {
                        palette.color(HOVER)
                    });
                    if nested_sidebar {
                        style
                    } else {
                        style.pr(rems(if show_sync_button { 5.5 } else { 1.875 }))
                    }
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if archived {
                        this.set_archived(project_index, agent_index, false, window, cx);
                        return;
                    }
                    this.sidebar_selection = index;
                    this.set_view(
                        WorkspaceView::Conversation(SessionLocation {
                            project_index,
                            agent_index,
                        }),
                        window,
                        cx,
                    );
                    this.focus_session_input(window, cx);
                    cx.notify();
                }))
                .when_some(agent.config.session_title(), |row, title| {
                    let title = title.to_owned();
                    row.tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
                })
                .when(!archived, |element| {
                    element
                        .on_drag(
                            AgentDrag {
                                id: agent_id,
                                project_index,
                                label: name.clone(),
                                order_index,
                            },
                            |drag: &AgentDrag, _, _, cx| cx.new(|_| drag.clone()),
                        )
                        .drag_over::<AgentDrag>(move |style, drag, _, _| {
                            if drag.id == agent_id
                                || (nested_sidebar && drag.project_index != project_index)
                            {
                                style
                            } else if drag.order_index < order_index {
                                style.border_b_2().border_color(palette.color(ACCENT))
                            } else {
                                style.border_t_2().border_color(palette.color(ACCENT))
                            }
                        })
                        .on_drop(cx.listener(move |this, drag: &AgentDrag, _, cx| {
                            this.move_agent(drag.id, agent_id, cx)
                        }))
                })
                .child(
                    if agent.config.terminal {
                        Icon::new(IconName::SquareTerminal)
                    } else {
                        known_agent(&agent.config.command)
                            .map_or_else(|| Icon::new(IconName::Bot), agent_icon)
                    }
                    .size(px(14.))
                    .text_color(palette.color(MUTED)),
                )
                .when(
                    !show_agent_status && !nested_sidebar && sync_counts.is_some(),
                    |row| {
                        row.child(
                            div()
                                .min_w(rems(0.875))
                                .h(rems(1.125))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_start()
                                .when_some(sync_counts, |slot, (ahead, behind)| {
                                    slot.child(sync_counts_badge(
                                        ("sync-agent", agent_id).into(),
                                        ahead,
                                        behind,
                                        palette,
                                    ))
                                }),
                        )
                    },
                )
                .child({
                    let title = div()
                        .when(nested_sidebar, |title| title.flex_1())
                        .when(!nested_sidebar, |title| {
                            title
                                .max_w(relative(0.55))
                                .when(!has_pull_requests, |title| title.flex_shrink_0())
                        })
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(rems(0.8125))
                        .text_color(palette.color(TEXT))
                        .child(name);
                    #[cfg(test)]
                    let title = title.id(("agent-title", agent_id)).test_support();
                    title
                })
                .when(!nested_sidebar, |row| {
                    let tooltip = format!("{} · {}", project.display_path(), project.branch);
                    row.child(
                        div()
                            .id(("session-branch", agent_id))
                            .flex_1()
                            .min_w(px(0.))
                            .text_right()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(rems(0.6875))
                            .text_color(palette.color(MUTED).opacity(0.75))
                            .group_hover(row_group.clone(), |style| style.invisible())
                            .child(project.branch.clone())
                            .tooltip(move |window, cx| {
                                Tooltip::new(tooltip.clone()).build(window, cx)
                            }),
                    )
                })
                .when(has_pull_requests, |row| {
                    row.child(pull_request_badge(
                        ("session-pr", agent_id).into(),
                        self.session_pull_requests(agent),
                        palette,
                    ))
                })
                .when(show_sync_button, |row| {
                    row.child(
                        Self::render_sync_button(
                            project_index,
                            sync_action(sync_counts),
                            sync_busy,
                            ("session-sync-action", agent_id).into(),
                            cx,
                        )
                        .absolute()
                        .right(rems(1.875))
                        .top(rems(0.125))
                        .invisible()
                        .group_hover(row_group.clone(), |style| style.visible()),
                    )
                })
                .when(pending > 0, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .rounded_sm()
                            .bg(palette.color(SURFACE))
                            .px_1()
                            .text_xs()
                            .text_color(palette.color(STATUS_QUESTION))
                            .child(format!("{pending} ?")),
                    )
                })
                .when(show_agent_status, |row| {
                    row.child(
                        div()
                            .absolute()
                            .right(rems(0.25))
                            .top(px(0.))
                            .bottom(px(0.))
                            .w(rems(1.375))
                            .flex()
                            .items_center()
                            .justify_center()
                            .group_hover(row_group.clone(), |style| style.invisible())
                            .child(status_badge(agent, palette)),
                    )
                })
                .child(
                    div()
                        .id(("archive-action", agent_id))
                        .absolute()
                        .right(rems(0.25))
                        .top(px(0.))
                        .bottom(px(0.))
                        .invisible()
                        .group_hover(row_group, |style| style.visible())
                        .flex()
                        .items_center()
                        .child(
                            sidebar_action(palette, selected && pane_color.is_none())
                                .id(("archive-button", agent_id))
                                .child(
                                    Icon::new(if archived {
                                        IconName::Undo2
                                    } else {
                                        IconName::Inbox
                                    })
                                    .size(px(14.))
                                    .text_color(palette.color(TEXT)),
                                )
                                .tooltip(move |window, cx| {
                                    Tooltip::new(if archived {
                                        "Restore session"
                                    } else {
                                        "Archive session"
                                    })
                                    .build(window, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.set_archived(
                                        project_index,
                                        agent_index,
                                        !archived,
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                );
            let view = cx.entity().clone();
            let can_refresh = has_pull_requests && !archived && project.ssh_host.is_none();
            let row = row.context_menu(move |menu, _, cx| {
                let target = view.read(cx).pane_layout.focused;
                let session_view = view.clone();
                let menu = menu.item(
                    PopupMenuItem::new("Open to the Side")
                        .icon(IconName::PanelRight)
                        .on_click(move |_, window, cx| {
                            session_view.update(cx, |this, cx| {
                                if let Some(location) = this.agent_location(agent_id) {
                                    this.open_session_to_side(location, target, window, cx);
                                }
                            });
                        }),
                );
                menu.when(can_refresh, |menu| {
                    menu.item(refresh_pull_request_item(view.clone(), agent_id))
                })
            });
            if nested_sidebar {
                session_rows
                    .entry(project_index)
                    .or_default()
                    .push(row.into_any_element());
            } else {
                project_list = project_list.child(row);
            }
        }
        let mut rendered_project = false;
        for (order_index, project_index) in self.sidebar_projects().into_iter().enumerate() {
            let project = &self.projects[project_index];
            let rows = session_rows.remove(&project_index).unwrap_or_default();
            let has_sessions = projects_with_sessions.contains(&project_index);
            if !nested_sidebar && has_sessions {
                continue;
            }
            let collapsed = !searching
                && session_query.is_empty()
                && self.collapsed_projects.contains(&project_index);
            if !has_sessions
                && ((session_query.is_empty() && (archive_view || active_only))
                    || !project.agents.is_empty())
            {
                continue;
            }
            let name = project
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| project.path.display().to_string());
            if !has_sessions
                && !session_query.is_empty()
                && [
                    name.as_str(),
                    project.path.to_str().unwrap_or_default(),
                    project.branch.as_str(),
                ]
                .iter()
                .all(|value| score(&session_query, value).is_none())
            {
                continue;
            }
            visible_sessions += usize::from(!has_sessions);
            let row_group = format!("project-row-{project_index}");
            let sync_counts = project
                .sync_counts
                .filter(|(ahead, behind)| *ahead > 0 || *behind > 0);
            let show_sync_button =
                sync_counts.is_some() && !project.agents.iter().any(|agent| agent.active_work);
            let sync_busy = self
                .sync
                .in_progress
                .contains(&(project.path.clone(), project.ssh_host.clone()));
            let marker = project.resolved_marker();
            let color = palette.project_color(marker.color);
            let project_view = cx.entity().clone();
            let header = sidebar_row()
                .id(("project", project_index))
                .when(nested_sidebar, |header| {
                    header.cursor_move().on_drag(
                        ProjectDrag {
                            project_index,
                            order_index,
                            label: name.clone(),
                        },
                        |drag: &ProjectDrag, _, _, cx| cx.new(|_| drag.clone()),
                    )
                })
                .group(row_group.clone())
                .hover(|style| style.bg(palette.color(HOVER)))
                .tooltip({
                    let path = project.display_path();
                    move |window, cx| Tooltip::new(path.clone()).build(window, cx)
                })
                .child(
                    div()
                        .id(("project-disclosure", project_index))
                        .w(rems(0.875))
                        .h(rems(1.125))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_start()
                        .when(has_sessions, |icon| {
                            icon.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_project(project_index, cx);
                                }))
                        })
                        .child(if has_sessions {
                            Icon::new(if collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .size(px(14.))
                            .text_color(palette.color(MUTED))
                        } else {
                            marker.render_icon(false, palette)
                        }),
                )
                .child(
                    div()
                        .id(("project-toggle", project_index))
                        .flex()
                        .items_center()
                        .gap_1()
                        .flex_shrink_1()
                        .min_w(px(0.))
                        .max_w(relative(0.55))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(rems(0.8125))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(palette.color(TEXT))
                        .when(has_sessions, |name| {
                            name.cursor_move()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_project(project_index, cx);
                                }))
                        })
                        .when(has_sessions, |row| {
                            row.child(marker.render_icon(!collapsed, palette))
                        })
                        .child(div().min_w_0().truncate().child(name)),
                )
                .when(!archive_view && has_sessions, |header| {
                    header.child(
                        sidebar_action(palette, false)
                            .id(("project-archive", project_index))
                            .invisible()
                            .group_hover(row_group.clone(), |style| style.visible())
                            .child(Icon::new(IconName::Inbox).size(px(14.)))
                            .tooltip(|window, cx| Tooltip::new("Archive project").build(window, cx))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.archive_project(project_index, window, cx);
                            })),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .items_center()
                        .gap_1()
                        .group_hover(row_group.clone(), |style| style.invisible())
                        .when(nested_sidebar, |metadata| {
                            metadata.child(div().flex_1().min_w(px(0.)).h(px(1.)).bg(
                                linear_gradient(
                                    90.,
                                    linear_color_stop(color.opacity(0.5), 0.),
                                    linear_color_stop(color.opacity(0.12), 1.),
                                ),
                            ))
                        })
                        .child(
                            div()
                                .id(("project-branch", project_index))
                                .when(!nested_sidebar, |branch| branch.flex_1())
                                .min_w(px(0.))
                                .max_w(relative(1.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_right()
                                .text_size(rems(0.6875))
                                .text_color(palette.color(MUTED).opacity(0.75))
                                .child(project.branch.clone())
                                .tooltip({
                                    let branch = project.branch.clone();
                                    move |window, cx| Tooltip::new(branch.clone()).build(window, cx)
                                }),
                        ),
                )
                .when_some(sync_counts, |header, (ahead, behind)| {
                    header.child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .child(
                                div()
                                    .id(("project-sync-counts", project_index))
                                    .overflow_hidden()
                                    .group_hover(row_group.clone(), |style| style.w_0().invisible())
                                    .child(sync_counts_badge(
                                        ("sync-project", project_index).into(),
                                        ahead,
                                        behind,
                                        palette,
                                    )),
                            )
                            .when(show_sync_button, |slot| {
                                slot.child(
                                    Self::render_sync_button(
                                        project_index,
                                        sync_action(sync_counts),
                                        sync_busy,
                                        ("sync-project-action", project_index).into(),
                                        cx,
                                    )
                                    .w_0()
                                    .px_0()
                                    .overflow_hidden()
                                    .invisible()
                                    .group_hover(row_group.clone(), |style| {
                                        style.w_auto().px_1().visible()
                                    }),
                                )
                            }),
                    )
                })
                .child(
                    sidebar_action(palette, false)
                        .id(("project-new-session", project_index))
                        .child(Icon::new(IconName::Plus).size(px(14.)))
                        .tooltip(|window, cx| {
                            Tooltip::new("New session in this project").build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_picker(PickerStep::Agents { project_index }, window, cx);
                        })),
                );
            #[cfg(test)]
            let header = header.test_support();
            let header = header.context_menu(move |menu, window, cx| {
                project_menu(menu, window, cx, &project_view, project_index)
            });
            project_list = project_list.child(
                div()
                    .id(("project-group", project_index))
                    .flex()
                    .flex_col()
                    .when(nested_sidebar && rendered_project, |group| group.mt_1())
                    .when(nested_sidebar, |group| {
                        group
                            .drag_over::<ProjectDrag>(move |style, drag, _, _| {
                                if drag.project_index == project_index {
                                    style
                                } else if drag.order_index < order_index {
                                    style.border_b_2().border_color(palette.color(ACCENT))
                                } else {
                                    style.border_t_2().border_color(palette.color(ACCENT))
                                }
                            })
                            .on_drop(cx.listener(move |this, drag: &ProjectDrag, _, cx| {
                                this.move_project(drag.project_index, project_index, cx);
                            }))
                    })
                    .child(header)
                    .when(has_sessions && !collapsed, |group| {
                        group.gap(row_gap).child(
                            div()
                                .flex()
                                .flex_col()
                                .when(colored_panes, |list| list.gap(row_gap))
                                .children(rows),
                        )
                    }),
            );
            rendered_project = true;
        }
        if visible_sessions == 0 && !session_query.is_empty() {
            project_list = project_list.child(
                div()
                    .px_3()
                    .py_3()
                    .text_xs()
                    .text_color(palette.color(MUTED))
                    .child("No matching sessions"),
            );
        } else if active_only && visible_sessions == 0 {
            project_list = project_list.child(
                div()
                    .px_3()
                    .py_3()
                    .text_xs()
                    .text_color(palette.color(MUTED))
                    .child("No active sessions"),
            );
        } else if session_query.is_empty() && archive_view && archived_count == 0 {
            project_list = project_list.child(
                div()
                    .px_3()
                    .py_3()
                    .text_xs()
                    .text_color(palette.color(MUTED))
                    .child("No archived sessions"),
            );
        }
        let viewport_width = f32::from(window.viewport_size().width);
        let sidebar_width = (viewport_width * self.sidebar_fraction).max(180.);
        let width_in_rems = sidebar_width / f32::from(window.rem_size());
        let show_new_label = width_in_rems >= 14.;
        let now = Instant::now();
        let activity_details = self.activity.details(now);
        let activity_time = (self.activity.enabled() && width_in_rems >= 15.).then(|| {
            let (minutes, _) = self.activity.minutes(now);
            format!("{}:{:02}", minutes / 60, minutes % 60)
        });
        let filter_view = cx.entity().clone();
        div()
            .w(px(sidebar_width))
            .min_w(px(180.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(palette.color(SIDEBAR))
            .child(
                div()
                    .p_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.sidebar_search).cleanable(true)),
                    )
                    .child(
                        Button::new("session-filter")
                            .ghost()
                            .compact()
                            .size(rems(1.75))
                            .flex_shrink_0()
                            .when(archive_view || active_only, |button| {
                                button.bg(palette.color(SELECTED))
                            })
                            .icon(Icon::empty().path("icons/list-filter.svg").size(px(14.)))
                            .tooltip(if archive_view {
                                "Filter sessions: Archived"
                            } else if active_only {
                                "Filter sessions: Active"
                            } else {
                                "Filter sessions: Current"
                            })
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, cx| {
                                let archived = matches!(
                                    filter_view.read(cx).view,
                                    WorkspaceView::Archive { .. }
                                );
                                let active_only =
                                    !archived && filter_view.read(cx).sidebar_active_only;
                                menu = menu.check_side(gpui_kit::component::Side::Right);
                                for (label, show_archived, show_active) in [
                                    ("Current sessions", false, false),
                                    ("Active sessions", false, true),
                                    ("Archived sessions", true, false),
                                ] {
                                    let view = filter_view.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .checked(
                                                archived == show_archived
                                                    && active_only == show_active,
                                            )
                                            .on_click(move |_, window, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.sidebar_active_only = show_active;
                                                    this.sidebar_selection = 0;
                                                    if matches!(
                                                        this.view,
                                                        WorkspaceView::Archive { .. }
                                                    ) != show_archived
                                                    {
                                                        this.set_view(
                                                            this.view.toggle_archive(),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                    this.sidebar_search.update(cx, |input, cx| {
                                                        input.focus(window, cx)
                                                    });
                                                    cx.notify();
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                    ),
            )
            .when(searching && visible_sessions > 0, |sidebar| {
                sidebar.child(
                    div()
                        .px_3()
                        .pb_2()
                        .text_xs()
                        .text_color(palette.color(MUTED))
                        .child(if cfg!(target_os = "macos") {
                            "Enter to open · Option+Enter to split"
                        } else {
                            "Enter to open · Alt+Enter to split"
                        }),
                )
            })
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .py_1()
                    .child(project_list),
            )
            .child(
                div()
                    .p_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child(
                        sidebar_action(palette, false)
                            .id("hide-sidebar")
                            .size(rems(1.75))
                            .child(Icon::new(IconName::PanelLeftClose).size(px(14.)))
                            .tooltip(|window, cx| {
                                Tooltip::new("Hide sidebar")
                                    .action(&ToggleSidebar, None)
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_sidebar(&ToggleSidebar, window, cx)
                            })),
                    )
                    .child(
                        sidebar_action(palette, false)
                            .id("open-settings")
                            .size(rems(1.75))
                            .child(Icon::new(IconName::Settings).size(px(14.)))
                            .tooltip(|window, cx| {
                                Tooltip::new("Settings")
                                    .action(&OpenSettings, None)
                                    .build(window, cx)
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1()
                            .child(
                                sidebar_action(palette, false)
                                    .id("mobile-access")
                                    .size(rems(1.75))
                                    .child(Icon::empty().path("icons/mobile.svg").size(px(14.)))
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Mobile access").build(window, cx)
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.show_mobile_link(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("sidebar-activity")
                                    .ghost()
                                    .xsmall()
                                    .compact()
                                    .size(rems(1.75))
                                    .text_color(palette.color(MUTED))
                                    .icon(gpui_kit::assets::IconName::Clock)
                                    .when_some(activity_time, |button, time| {
                                        button.w(rems(3.75)).label(time)
                                    })
                                    .accessibility_label(format!("Activity. {activity_details}"))
                                    .tooltip(activity_details)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_settings_section(
                                            settings::SettingsSection::Activity,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        sidebar_action(palette, new_session_view)
                            .id("quick-open")
                            .ml_auto()
                            .size(rems(1.75))
                            .when(show_new_label, |button| button.w_auto().px_2().gap_1())
                            .text_xs()
                            .child(Icon::new(IconName::Plus).size(px(14.)).text_color(
                                palette.color(if new_session_view { TEXT } else { MUTED }),
                            ))
                            .when(show_new_label, |button| button.child("New"))
                            .tooltip(|window, cx| {
                                Tooltip::new("New session in folder")
                                    .action(&QuickOpen, None)
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_picker(PickerStep::Folders, window, cx)
                            })),
                    ),
            )
    }
}
