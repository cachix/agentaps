use super::*;
use gpui_kit::{
    Bounds, Context, FocusHandle, IntoElement, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, NavigationDirection, Pixels, Point, Render, ScrollWheelEvent,
    Subscription, Task, canvas, div, prelude::*, px,
};

pub(crate) struct WindowPanel {
    pub(super) commands: channel::Sender<Command>,
    presentation: Presentation,
    latest: watch::Receiver<Presentation>,
    bounds: Bounds<Pixels>,
    last_pointer: Point<Pixels>,
    viewport: Viewport,
    visible: bool,
    focus: FocusHandle,
    pub split_fraction: f32,
    held: Vec<MouseButton>,
    _updates: Task<()>,
    _paste: Task<()>,
    paste: async_channel::Sender<std::os::fd::OwnedFd>,
    _focus_subscriptions: [Subscription; 2],
}

impl WindowPanel {
    pub(super) fn new(
        commands: channel::Sender<Command>,
        mut updates: watch::Receiver<Presentation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let (paste, requests) = async_channel::bounded::<std::os::fd::OwnedFd>(2);
        let paste_task = cx.spawn_in(window, async move |panel, cx| {
            while let Ok(fd) = requests.recv().await {
                let Ok(Some(read)) = panel.update_in(cx, |panel, w, cx| {
                    panel.focused(w).then(|| cx.read_from_clipboard_async())
                }) else {
                    continue;
                };
                if let Ok(Some(item)) = read.await
                    && let Some(text) = item.text()
                {
                    smol::unblock(move || {
                        use std::io::Write;
                        let _ = std::fs::File::from(fd).write_all(text.as_bytes());
                    })
                    .await;
                }
            }
        });
        let focused = cx.on_focus(&focus, window, |panel, _, _| {
            if panel.visible {
                let _ = panel.commands.send(Command::Clipboard(panel.paste.clone()));
                let _ = panel.commands.send(Command::Focus(true));
            }
        });
        let blur = cx.on_blur(&focus, window, |panel, _, _| {
            panel.cancel_buttons();
            let _ = panel.commands.send(Command::Focus(false));
        });
        cx.on_release(|panel, cx| {
            if let Some(old) = panel.presentation.frame.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();
        let latest = updates.clone();
        let task = cx.spawn_in(window, async move |panel, cx| {
            while updates.changed().await.is_ok() {
                let next = updates.borrow_and_update().clone();
                if panel
                    .update_in(cx, |panel, window, cx| {
                        if panel.presentation.frame != next.frame
                            && let Some(old) = panel.presentation.frame.take()
                        {
                            let _ = window.drop_image(old);
                        }
                        if let Some(text) = &next.copied
                            && (next.copy_version != panel.presentation.copy_version
                                || panel.presentation.copied.is_none())
                        {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                text.to_string(),
                            ));
                        }
                        panel.presentation = next;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = panel.update_in(cx, |panel, _, cx| {
                if let Some(old) = panel.presentation.frame.take() {
                    cx.drop_image(old, None);
                }
                panel.presentation = Presentation::default();
                cx.notify();
            });
        });
        Self {
            commands,
            presentation: Presentation::default(),
            latest,
            bounds: Bounds::default(),
            last_pointer: Point::default(),
            viewport: Viewport::default(),
            visible: false,
            focus,
            split_fraction: 0.5,
            held: Vec::new(),
            _updates: task,
            _paste: paste_task,
            paste,
            _focus_subscriptions: [focused, blur],
        }
    }

    pub fn has_windows(&self) -> bool {
        !self.latest.borrow().windows.is_empty()
    }
    pub fn last_launch(&self) -> Option<(u64, super::Launcher)> {
        self.latest.borrow().launched
    }
    pub fn windows(&self) -> &[(u64, String)] {
        &self.presentation.windows
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }
    pub fn focused(&self, window: &Window) -> bool {
        self.visible && self.focus.is_focused(window)
    }
    pub fn select(&self, id: u64) {
        let _ = self.commands.send(Command::Select(id));
    }
    pub fn close_active(&self) {
        if let Some(id) = self.active() {
            let _ = self.commands.send(Command::Close(id));
        }
    }
    pub fn active(&self) -> Option<u64> {
        self.presentation.active()
    }
    pub fn set_visible(&mut self, visible: bool, window: &Window) {
        if self.visible != visible {
            if !visible {
                self.cancel_buttons();
            }
            self.visible = visible;
            let _ = self.commands.send(Command::Visible(visible));
            if visible && window.is_window_active() && self.focus.is_focused(window) {
                let _ = self.commands.send(Command::Clipboard(self.paste.clone()));
                let _ = self.commands.send(Command::Focus(true));
            }
        }
    }
    fn pointer(&mut self, at: Point<Pixels>, action: PointerAction) {
        self.last_pointer = at;
        if let Some(id) = self.active() {
            let local = at - self.bounds.origin;
            let _ = self.commands.send(Command::Pointer(
                id,
                Pointer {
                    x: f64::from(f32::from(local.x)),
                    y: f64::from(f32::from(local.y)),
                    action,
                },
            ));
        }
    }
    fn button(button: MouseButton) -> u32 {
        match button {
            MouseButton::Left => 0x110,
            MouseButton::Right => 0x111,
            MouseButton::Middle => 0x112,
            MouseButton::Navigate(NavigationDirection::Back) => 0x113,
            MouseButton::Navigate(NavigationDirection::Forward) => 0x114,
        }
    }
    fn cancel_buttons(&mut self) {
        for button in std::mem::take(&mut self.held) {
            self.pointer(
                self.last_pointer,
                PointerAction::Button(Self::button(button), false),
            );
        }
    }
    fn release(&mut self, event: &MouseUpEvent) {
        if self.held.contains(&event.button) {
            self.held.retain(|b| *b != event.button);
            self.pointer(
                event.position,
                PointerAction::Button(Self::button(event.button), false),
            );
        }
    }
    pub fn intercept(&self, stroke: &gpui_kit::Keystroke, window: &Window) -> bool {
        if self.visible && self.focus.is_focused(window) && self.has_windows() {
            self.key(stroke, true);
            true
        } else {
            false
        }
    }

    fn key(&self, stroke: &gpui_kit::Keystroke, down: bool) {
        if let Some(id) = self.active() {
            let _ = self.commands.send(Command::Key(
                id,
                Key {
                    key: stroke.key.clone(),
                    text: stroke.key_char.clone(),
                    modifiers: stroke.modifiers,
                    down,
                },
            ));
        }
    }
}

impl Render for WindowPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let image = self.presentation.frame.clone();
        let mut content = div()
            .id("wayland-surface")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(|p, e: &gpui_kit::ModifiersChangedEvent, _, _| {
                let _ = p.commands.send(Command::Modifiers(e.modifiers));
            }))
            .on_key_up(cx.listener(|p, e: &KeyUpEvent, _, cx| {
                p.key(&e.keystroke, false);
                cx.stop_propagation();
            }))
            .on_any_mouse_down(cx.listener(|p, e: &MouseDownEvent, w, cx| {
                w.focus(&p.focus, cx);
                let _ = p.commands.send(Command::Focus(true));
                p.held.push(e.button);
                p.pointer(
                    e.position,
                    PointerAction::Button(Self::button(e.button), true),
                );
                cx.stop_propagation();
            }))
            .on_mouse_move(
                cx.listener(|p, e: &MouseMoveEvent, _, _| {
                    p.pointer(e.position, PointerAction::Move)
                }),
            )
            .on_scroll_wheel(cx.listener(|p, e: &ScrollWheelEvent, w, cx| {
                let d = e.delta.pixel_delta(w.line_height());
                p.pointer(
                    e.position,
                    PointerAction::Scroll(f32::from(d.x).into(), f32::from(d.y).into()),
                );
                cx.stop_propagation();
            }));
        for button in [
            MouseButton::Left,
            MouseButton::Middle,
            MouseButton::Right,
            MouseButton::Navigate(NavigationDirection::Back),
            MouseButton::Navigate(NavigationDirection::Forward),
        ] {
            content = content
                .on_mouse_up(button, cx.listener(|p, e, _, _| p.release(e)))
                .on_mouse_up_out(button, cx.listener(|p, e, _, _| p.release(e)));
        }
        content = content.child(
            canvas(
                move |bounds, window, cx| {
                    entity.update(cx, |panel, _| {
                        panel.bounds = bounds;
                        let viewport = Viewport {
                            width: f32::from(bounds.size.width).round().max(1.) as i32,
                            height: f32::from(bounds.size.height).round().max(1.) as i32,
                            scale: window.scale_factor(),
                        };
                        if viewport != panel.viewport {
                            panel.viewport = viewport;
                            let _ = panel.commands.send(Command::Resize(viewport));
                        }
                    });
                },
                move |bounds, _, window, _| {
                    if let Some(image) = image {
                        let _ =
                            window.paint_image(bounds, bounds, Default::default(), image, 0, false);
                    }
                },
            )
            .absolute()
            .size_full(),
        );
        div()
            .size_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn returning_to_the_window_restores_guest_focus_without_a_click(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (send, recv) = channel::channel();
        let (updates, rx) = watch::channel(Presentation::default());
        let (panel, cx) = cx.add_window_view(|window, cx| WindowPanel::new(send, rx, window, cx));
        updates.send_modify(|view| view.windows = [(1, "Editor".into())].into());
        cx.update(|window, cx| {
            window.activate_window();
            panel.update(cx, |panel, _| panel.set_visible(true, window));
        });
        cx.run_until_parked();
        let center = cx.update(|_, cx| panel.read(cx).bounds.center());
        cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
        let commands = || std::iter::from_fn(|| recv.try_recv().ok()).collect::<Vec<_>>();
        assert!(commands().iter().any(|cmd| matches!(
            cmd,
            Command::Pointer(
                1,
                Pointer {
                    action: PointerAction::Button(0x110, true),
                    ..
                }
            )
        )));
        cx.deactivate_window();
        let lost = commands();
        assert!(lost.iter().any(|cmd| matches!(cmd, Command::Focus(false))));
        assert!(lost.iter().any(|cmd| matches!(
            cmd,
            Command::Pointer(
                1,
                Pointer {
                    action: PointerAction::Button(0x110, false),
                    ..
                }
            )
        )));
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert!(
            commands()
                .iter()
                .any(|cmd| matches!(cmd, Command::Focus(true)))
        );
        cx.update(|window, cx| {
            assert!(
                panel
                    .read(cx)
                    .intercept(&gpui_kit::Keystroke::parse("a").unwrap(), window)
            )
        });
        assert!(
            commands()
                .iter()
                .any(|cmd| matches!(cmd, Command::Key(1, key) if key.down && key.key == "a"))
        );
    }
}
