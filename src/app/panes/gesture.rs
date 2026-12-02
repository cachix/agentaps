use super::*;
use crate::panes::Landing;
use gpui_kit::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point};

pub(in crate::app) enum PaneGesture {
    Move {
        source: u64,
        landing: Option<(u64, Landing)>,
    },
    Resize {
        start: Point<Pixels>,
        current: Point<Pixels>,
        grips: Vec<Grip>,
    },
}

pub(in crate::app) struct Grip {
    id: u64,
    direction: Direction,
    first: f32,
    total: f32,
    trailing: bool,
}

impl PaneGesture {
    fn button(&self) -> MouseButton {
        match self {
            Self::Move { .. } => MouseButton::Left,
            Self::Resize { .. } => MouseButton::Right,
        }
    }

    pub(in crate::app) fn cursor(&self) -> gpui_kit::CursorStyle {
        use gpui_kit::CursorStyle;
        match self {
            Self::Move { .. } => CursorStyle::ClosedHand,
            Self::Resize { grips, .. } => match grips.as_slice() {
                [grip] if grip.direction == Direction::Right => CursorStyle::ResizeLeftRight,
                [_] => CursorStyle::ResizeUpDown,
                [x, y] if x.trailing == y.trailing => CursorStyle::ResizeUpLeftDownRight,
                _ => CursorStyle::ResizeUpRightDownLeft,
            },
        }
    }

    pub(in crate::app) fn apply_resize(&self, tree: &mut Node) {
        if let Self::Resize {
            start,
            current,
            grips,
        } = self
        {
            let delta = *current - *start;
            for grip in grips {
                let offset = match grip.direction {
                    Direction::Right => delta.x,
                    Direction::Down => delta.y,
                };
                tree.resize(grip.id, grip.first + f32::from(offset), grip.total);
            }
        }
    }
}

impl Workspace {
    pub(in crate::app) fn begin_pane_gesture(
        &mut self,
        id: u64,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.pane_layout.focused != id;
        self.activate_pane(id, cx);
        if changed && !self.pane_focus.contains_focused(window, cx) {
            self.focus_pane_content(window, cx);
        }
        if !event.modifiers.alt || self.inactive_panes.is_empty() {
            return;
        }
        let gesture = match event.button {
            MouseButton::Left => PaneGesture::Move {
                source: id,
                landing: None,
            },
            MouseButton::Right => {
                let Some(edges) = self.pane_layout.root.bordering_splits(id) else {
                    return;
                };
                let center = self.pane_bounds[&id].get().center();
                let mut grips = Vec::new();
                for (direction, pair, high) in [
                    (Direction::Right, &edges[..2], event.position.x >= center.x),
                    (Direction::Down, &edges[2..], event.position.y >= center.y),
                ] {
                    let Some(id) = pair[usize::from(high)].or(pair[usize::from(!high)]) else {
                        continue;
                    };
                    let bounds = self.pane_bounds[&id].get();
                    let Some((first, second)) =
                        self.pane_layout.root.find_mut(id).and_then(|node| {
                            node.sizes(bounds.size.width.into(), bounds.size.height.into())
                        })
                    else {
                        continue;
                    };
                    grips.push(Grip {
                        id,
                        direction,
                        first,
                        total: first + second,
                        trailing: pair[1] == Some(id),
                    });
                }
                if grips.is_empty() {
                    return;
                }
                PaneGesture::Resize {
                    start: event.position,
                    current: event.position,
                    grips,
                }
            }
            _ => return,
        };
        if !self.pane_focus.contains_focused(window, cx) {
            self.focus_pane_content(window, cx);
        }
        self.pane_gesture = Some(gesture);
        cx.stop_propagation();
        cx.notify();
    }

    fn landing_at(&self, source: u64, position: Point<Pixels>) -> Option<(u64, Landing)> {
        if !self.pane_scroll.bounds().contains(&position) {
            return None;
        }
        self.pane_layout
            .root
            .panes()
            .into_iter()
            .find_map(|(id, _)| {
                let bounds = self.pane_bounds.get(&id)?.get();
                (id != source && bounds.contains(&position)).then(|| {
                    let local = position - bounds.origin;
                    (
                        id,
                        Landing::at(local.x / bounds.size.width, local.y / bounds.size.height),
                    )
                })
            })
    }

    pub(in crate::app) fn move_pane_pointer(
        &mut self,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(gesture) = self.pane_gesture.as_ref() else {
            return;
        };
        cx.stop_propagation();
        if event.pressed_button != Some(gesture.button()) || !event.modifiers.alt {
            self.cancel_pane_gesture(cx);
            return;
        }
        let landing = match gesture {
            PaneGesture::Move { source, .. } => self.landing_at(*source, event.position),
            PaneGesture::Resize { .. } => None,
        };
        match self.pane_gesture.as_mut().unwrap() {
            PaneGesture::Move {
                landing: previous, ..
            } => {
                if *previous == landing {
                    return;
                }
                *previous = landing;
            }
            PaneGesture::Resize { current, .. } => *current = event.position,
        }
        cx.notify();
    }

    pub(in crate::app) fn finish_pane_gesture(
        &mut self,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(mut gesture) = self.pane_gesture.take() else {
            return;
        };
        cx.stop_propagation();
        cx.notify();
        if event.button != gesture.button() || !event.modifiers.alt {
            return;
        }
        match &mut gesture {
            PaneGesture::Move { source, .. } => {
                let Some((target, landing)) = self.landing_at(*source, event.position) else {
                    return;
                };
                let Some(tree) =
                    self.pane_layout
                        .root
                        .moved(*source, target, landing, self.next_pane_id)
                else {
                    return;
                };
                if matches!(landing, Landing::Side { .. }) {
                    self.next_pane_id += 1;
                }
                self.pane_layout.root = tree;
                self.pane_bounds
                    .retain(|id, _| self.pane_layout.root.find_mut(*id).is_some());
            }
            PaneGesture::Resize { current, .. } => {
                *current = event.position;
                gesture.apply_resize(&mut self.pane_layout.root);
            }
        }
        self.persist();
    }

    pub(in crate::app) fn cancel_pane_gesture(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pane_gesture.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }
}
