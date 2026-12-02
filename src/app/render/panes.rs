use super::*;
use crate::app::panes::PaneGesture;
use crate::panes::{Direction, Node};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu};
use gpui_kit::{MouseMoveEvent, MouseUpEvent};

#[derive(Clone)]
struct PaneResize {
    split_id: u64,
    #[cfg(target_os = "linux")]
    window_panel: Option<Entity<crate::wayland::WindowPanel>>,
    direction: Direction,
    bounds: std::rc::Rc<std::cell::Cell<Bounds<gpui_kit::Pixels>>>,
}

impl Render for PaneResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl PaneResize {
    fn handle(self, offset: f32, palette: theme::Palette) -> gpui_kit::Div {
        let right = self.direction == Direction::Right;
        div()
            .absolute()
            .when(right, |divider| {
                divider
                    .left(px(offset))
                    .top_0()
                    .w(px(crate::panes::DIVIDER))
                    .h_full()
            })
            .when(!right, |divider| {
                divider
                    .top(px(offset))
                    .left_0()
                    .h(px(crate::panes::DIVIDER))
                    .w_full()
            })
            .bg(palette.color(BORDER))
            .child(
                div()
                    .id(("pane-divider", self.split_id))
                    .absolute()
                    .occlude()
                    .when(right, |target| {
                        target
                            .left(px(-2.5))
                            .top_0()
                            .w(px(6.))
                            .h_full()
                            .cursor_ew_resize()
                    })
                    .when(!right, |target| {
                        target
                            .top(px(-2.5))
                            .left_0()
                            .h(px(6.))
                            .w_full()
                            .cursor_ns_resize()
                    })
                    .hover(|style| style.bg(palette.color(ACCENT).opacity(0.3)))
                    .on_drag(self, move |drag, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| drag.clone())
                    }),
            )
    }
}

impl Workspace {
    /// Build pane actions at menu-open time so resize limits reflect the current bounds.
    pub(in crate::app) fn pane_menu_items(
        menu: PopupMenu,
        pane_id: u64,
        view: &Entity<Self>,
        cx: &App,
    ) -> PopupMenu {
        let workspace = view.read(cx);
        let can_right = workspace.can_split_pane(pane_id, Direction::Right);
        let can_down = workspace.can_split_pane(pane_id, Direction::Down);
        let can_close = workspace.can_close_pane();
        let terminal = workspace.can_new_terminal_at(pane_id);
        let mut menu = menu;
        for (label, direction, enabled, shell) in [
            ("Split Right", Some(Direction::Right), can_right, false),
            ("Split Down", Some(Direction::Down), can_down, false),
            ("New Terminal", None, terminal, true),
            (
                "Split Terminal Right",
                Some(Direction::Right),
                terminal && can_right,
                true,
            ),
            (
                "Split Terminal Down",
                Some(Direction::Down),
                terminal && can_down,
                true,
            ),
        ] {
            if shell
                && !cfg!(all(
                    feature = "rio-terminal",
                    any(target_os = "linux", target_os = "macos")
                ))
            {
                continue;
            }
            let view = view.clone();
            let icon = match direction {
                Some(Direction::Right) => IconName::PanelRight,
                Some(Direction::Down) => IconName::PanelBottom,
                None => IconName::SquareTerminal,
            };
            menu = menu.item(
                PopupMenuItem::new(label)
                    .icon(icon)
                    .disabled(!enabled)
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            if this.activate_pane(pane_id, cx) {
                                if shell {
                                    this.new_terminal_pane(direction, window, cx);
                                } else if let Some(direction) = direction {
                                    this.split_pane(direction, window, cx);
                                }
                            }
                        });
                    }),
            );
        }
        let view = view.clone();
        menu.item(PopupMenuItem::separator()).item(
            PopupMenuItem::new("Close Pane")
                .icon(IconName::Close)
                .disabled(!can_close)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        if this.activate_pane(pane_id, cx) {
                            this.close_pane(window, cx);
                        }
                    });
                }),
        )
    }

    pub(in crate::app) fn pane_close_button(&self, cx: &Context<Self>) -> Button {
        Button::new(("pane-close", self.pane_id))
            .compact()
            .ghost()
            .icon(IconName::Close)
            .accessibility_label("Close pane")
            .tooltip("Close pane")
            .disabled(!self.can_close_pane())
            .on_click(self.pane_listener(cx, |this, _, window, cx| this.close_pane(window, cx)))
    }

    pub(in crate::app) fn pane_controls(&self, cx: &Context<Self>) -> Div {
        let id = self.pane_id;
        let view = cx.entity();
        #[cfg(target_os = "linux")]
        let app_session = self.view.displayed_session().and_then(|session| {
            let agent = &self.projects[session.project_index].agents[session.agent_index].config;
            (agent.terminal && self.displays.get(&agent.id).is_some_and(|d| d.attached))
                .then_some(agent.id)
        });
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(
                Button::new(("pane-menu", id))
                    .ghost()
                    .compact()
                    .icon(IconName::Ellipsis)
                    .accessibility_label("Pane actions")
                    .tooltip("Pane actions")
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                        #[cfg(target_os = "linux")]
                        let menu = if let Some(agent) = app_session {
                            Self::app_window_menu(&view, menu, id, agent, cx)
                                .item(PopupMenuItem::separator())
                        } else {
                            menu
                        };
                        Self::pane_menu_items(menu, id, &view, cx)
                    }),
            )
            .child(self.pane_close_button(cx))
    }

    fn render_pane_tree(
        &mut self,
        node: &Node,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let palette = theme::palette(cx);
        match node {
            Node::Pane { id, .. } => {
                let id = *id;
                let focus = if id == self.pane_id {
                    self.pane_focus.clone()
                } else {
                    self.inactive_panes[&id].focus.clone()
                };
                let bounds = self.pane_bounds.entry(id).or_default().clone();
                let content = self
                    .with_pane(id, cx, |this, cx| {
                        #[cfg(target_os = "linux")]
                        let panel = this
                            .view
                            .displayed_session()
                            .and_then(|session| this.session_window_panel(session, cx));
                        #[cfg(target_os = "linux")]
                        let side_by_side = width >= 720.;
                        #[cfg(target_os = "linux")]
                        let compact_app = panel.is_some() && !side_by_side;
                        #[cfg(target_os = "linux")]
                        let panel = panel.filter(|_| {
                            side_by_side
                                && this.view.displayed_session().is_some_and(|s| {
                                    !this.projects[s.project_index].agents[s.agent_index]
                                        .config
                                        .terminal
                                })
                        });
                        #[cfg(target_os = "linux")]
                        let (chat_width, chat_height) = if let Some(panel) = &panel {
                            let minimum = crate::panes::MIN_WIDTH / (width - crate::panes::DIVIDER);
                            let ratio = panel.read(cx).split_fraction.clamp(minimum, 1. - minimum);
                            ((width - crate::panes::DIVIDER) * ratio, height)
                        } else {
                            (width, height)
                        };
                        #[cfg(not(target_os = "linux"))]
                        let (chat_width, chat_height) = (width, height);
                        this.conversation.viewport_height = chat_height;
                        this.conversation.resize_composers(this.font_scale, cx);
                        let chat = div()
                            .flex_1()
                            .min_h(px(0.))
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .relative();
                        let chat = if matches!(this.view, WorkspaceView::NewSession { .. }) {
                            #[cfg(all(target_os = "linux", feature = "rio-terminal"))]
                            this.prepare_picker_launcher(window, cx);
                            this.render_picker(chat, cx)
                        } else if let Some(session) = this.view.displayed_session() {
                            this.sync_chat_rows(session.project_index, session.agent_index);
                            let conversation = this.render_conversation(
                                chat,
                                session,
                                chat_width,
                                #[cfg(target_os = "linux")]
                                compact_app,
                                window,
                                cx,
                            );
                            #[cfg(target_os = "linux")]
                            if let Some(panel) = panel {
                                let divider = PaneResize {
                                    split_id: id,
                                    direction: Direction::Right,
                                    bounds: bounds.clone(),
                                    window_panel: Some(panel.clone()),
                                }
                                .handle(chat_width, palette);
                                return div()
                                    .size_full()
                                    .relative()
                                    .flex()
                                    .child(
                                        div()
                                            .w(px(chat_width))
                                            .h(px(chat_height))
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .child(conversation.size_full()),
                                    )
                                    .child(div().flex_shrink_0().w(px(crate::panes::DIVIDER)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .min_h_0()
                                            .overflow_hidden()
                                            .child(panel),
                                    )
                                    .child(divider);
                            }
                            conversation
                        } else {
                            chat.child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(palette.color(MUTED))
                                            .child("Select a sidebar session or start a new one."),
                                    )
                                    .child(
                                        Button::new(("pane-new", id))
                                            .ghost()
                                            .label("New Session")
                                            .on_click(this.pane_listener(
                                                cx,
                                                |this, _, window, cx| {
                                                    this.open_picker(
                                                        PickerStep::Folders,
                                                        window,
                                                        cx,
                                                    )
                                                },
                                            )),
                                    ),
                            )
                        };
                        let has_header = this.view.displayed_session().is_some();
                        let menu = div().id(("pane-context", id)).absolute().inset_0();
                        let view = cx.entity().clone();
                        div()
                            .size_full()
                            .relative()
                            .flex()
                            .flex_col()
                            .child(menu.context_menu(move |menu, _, cx| {
                                Self::pane_menu_items(menu, id, &view, cx)
                            }))
                            .when(!has_header, |pane| {
                                pane.child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .px_2()
                                        .py_1()
                                        .child(this.pane_controls(cx)),
                                )
                            })
                            .child(chat)
                    })
                    .unwrap();
                div()
                    .id(("chat-pane", id))
                    .track_focus(&focus)
                    .w(px(width))
                    .h(px(height))
                    .flex_shrink_0()
                    .relative()
                    .overflow_hidden()
                    .child(
                        gpui_kit::canvas(
                            move |rect, _, _| {
                                bounds.set(rect);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(content)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .capture_any_mouse_down(cx.listener(move |this, event, window, cx| {
                                this.begin_pane_gesture(id, event, window, cx)
                            })),
                    )
                    .when(
                        id == self.pane_layout.focused && !self.inactive_panes.is_empty(),
                        |pane| {
                            pane.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .w_full()
                                    .h(px(2.))
                                    .bg(palette.color(ACCENT)),
                            )
                        },
                    )
                    .into_any_element()
            }
            Node::Split {
                id,
                direction,
                first,
                second,
                ..
            } => {
                let (a, b) = node.sizes(width, height).unwrap();
                let right = *direction == Direction::Right;
                let first = self.render_pane_tree(
                    first,
                    if right { a } else { width },
                    if right { height } else { a },
                    window,
                    cx,
                );
                let second = self.render_pane_tree(
                    second,
                    if right { b } else { width },
                    if right { height } else { b },
                    window,
                    cx,
                );
                let bounds = self.pane_bounds.entry(*id).or_default().clone();
                let split_id = *id;
                let direction = *direction;
                let divider = PaneResize {
                    split_id,
                    direction,
                    bounds: bounds.clone(),
                    #[cfg(target_os = "linux")]
                    window_panel: None,
                }
                .handle(a, palette);
                div()
                    .id(("pane-split", split_id))
                    .w(px(width))
                    .h(px(height))
                    .flex_shrink_0()
                    .relative()
                    .flex()
                    .when(!right, |split| split.flex_col())
                    .child(
                        gpui_kit::canvas(
                            move |rect, _, _| {
                                bounds.set(rect);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(first)
                    .child(
                        div()
                            .flex_shrink_0()
                            .when(right, |gap| gap.w(px(crate::panes::DIVIDER)).h_full())
                            .when(!right, |gap| gap.h(px(crate::panes::DIVIDER)).w_full()),
                    )
                    .child(second)
                    // Paint the grab area above both panes so its outer edges receive input.
                    .child(divider)
                    .into_any_element()
            }
        }
    }

    pub(in crate::app) fn render_panes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        self.reconcile_panes();
        let mut layout = self.pane_layout.root.clone();
        if let Some(gesture) = &self.pane_gesture {
            gesture.apply_resize(&mut layout);
        }
        let minimum = layout.minimum_size();
        let viewport = window.viewport_size();
        let measured = self.pane_area_bounds.get().size;
        let available_width = if measured.width > px(0.) {
            f32::from(measured.width)
        } else {
            f32::from(viewport.width) * (1. - self.sidebar_fraction) - 6.
        };
        let available_height = if measured.height > px(0.) {
            f32::from(measured.height)
        } else {
            f32::from(viewport.height)
        };
        let available_width = available_width * if self.diff.visible { 0.5 } else { 1. };
        let width = available_width.max(minimum.0);
        let height = available_height.max(minimum.1);
        let area_bounds = self.pane_area_bounds.clone();
        let view = cx.entity().downgrade();
        let tree = self.render_pane_tree(&layout, width, height, window, cx);
        let guide = match &self.pane_gesture {
            Some(PaneGesture::Move {
                source,
                landing: Some((target, landing)),
            }) => layout
                .moved(*source, *target, *landing, self.next_pane_id)
                .and_then(|tree| {
                    let min = tree.minimum_size();
                    let w = available_width.max(min.0);
                    let h = available_height.max(min.1);
                    let (x, y, width, height) = tree.rect(*source, w, h)?;
                    let offset = self.pane_scroll.offset();
                    let viewport = self.pane_scroll.bounds().size;
                    let dx = (viewport.width - px(w)).min(px(0.)).max(offset.x) - offset.x;
                    let dy = (viewport.height - px(h)).min(px(0.)).max(offset.y) - offset.y;
                    Some((x + f32::from(dx), y + f32::from(dy), width, height))
                }),
            _ => None,
        };
        let tree = div()
            .relative()
            .w(px(width))
            .h(px(height))
            .child(tree)
            .when_some(guide, |tree, (x, y, w, h)| {
                let accent = theme::palette(cx).color(ACCENT);
                tree.child(
                    div()
                        .debug_selector(|| "pane-landing-guide".into())
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .border_2()
                        .border_color(accent)
                        .bg(accent.opacity(0.18)),
                )
            });
        let pointer = cx.entity().downgrade();
        let mut content = div()
            .id("pane-area")
            .relative()
            .child(
                gpui_kit::canvas(
                    move |bounds, _, cx| {
                        let previous = area_bounds.replace(bounds);
                        if previous.size != bounds.size {
                            view.update(cx, |_, cx| cx.notify()).ok();
                        }
                    },
                    move |_, _, window, _| {
                        let moving = pointer.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase.capture() {
                                let _ =
                                    moving.update(cx, |this, cx| this.move_pane_pointer(event, cx));
                            }
                        });
                        let dropping = pointer.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase.capture() {
                                let _ = dropping
                                    .update(cx, |this, cx| this.finish_pane_gesture(event, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .flex()
            .child(
                div()
                    .id("pane-layout-scroll")
                    .track_scroll(&self.pane_scroll)
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .overflow_scroll()
                    .child(tree),
            );
        if self.diff.visible {
            let diff = if let Some(session) = self.view.displayed_session() {
                if self.projects[session.project_index].ssh_host.is_none() {
                    self.render_diff(div().flex_1().min_w(px(0.)).h_full().flex().flex_col(), cx)
                } else {
                    div()
                        .flex_1()
                        .p_4()
                        .child("Diff review for SSH projects is not available yet.")
                }
            } else {
                div()
                    .flex_1()
                    .p_4()
                    .child("Select a session to review its diff.")
            };
            content = content.child(diff);
        }
        content
            .when_some(self.pane_gesture.as_ref(), |content, gesture| {
                content.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .cursor(gesture.cursor()),
                )
            })
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui_kit::ModifiersChangedEvent, _, cx| {
                    if !event.modifiers.alt {
                        this.cancel_pane_gesture(cx);
                    }
                },
            ))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<PaneResize>, _, cx| {
                    let drag = event.drag(cx);
                    let bounds = drag.bounds.get();
                    #[cfg(target_os = "linux")]
                    if let Some(panel) = drag.window_panel.clone() {
                        let (position, length) = match drag.direction {
                            Direction::Right => {
                                (event.event.position.x - bounds.left(), bounds.size.width)
                            }
                            Direction::Down => {
                                (event.event.position.y - bounds.top(), bounds.size.height)
                            }
                        };
                        let length = f32::from(length) - crate::panes::DIVIDER;
                        if length >= 2. * crate::panes::MIN_WIDTH {
                            panel.update(cx, |panel, _| {
                                panel.split_fraction = (f32::from(position) / length).clamp(
                                    crate::panes::MIN_WIDTH / length,
                                    1. - crate::panes::MIN_WIDTH / length,
                                )
                            });
                            cx.notify();
                        }
                        return;
                    }
                    let (position, size) = match drag.direction {
                        Direction::Right => {
                            (event.event.position.x - bounds.origin.x, bounds.size.width)
                        }
                        Direction::Down => {
                            (event.event.position.y - bounds.origin.y, bounds.size.height)
                        }
                    };
                    this.pane_layout.root.resize(
                        drag.split_id,
                        position.into(),
                        f32::from(size) - crate::panes::DIVIDER,
                    );
                    this.persistence.dirty = true;
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}
