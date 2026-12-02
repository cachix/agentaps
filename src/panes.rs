//! Serializable desktop pane layout, independent of GPUI and agent processes.
use serde::{Deserialize, Serialize};

pub(crate) const MIN_WIDTH: f32 = 320.;
pub(crate) const MIN_HEIGHT: f32 = 280.;
pub(crate) const DIVIDER: f32 = 1.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    Right,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneSide {
    Left,
    Right,
    Up,
    Down,
}

impl PaneSide {
    fn axis(self) -> Direction {
        match self {
            Self::Left | Self::Right => Direction::Right,
            Self::Up | Self::Down => Direction::Down,
        }
    }
}

type Rect = (f32, f32, f32, f32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Landing {
    Swap,
    Side { direction: Direction, before: bool },
}

impl Landing {
    pub(crate) fn at(x: f32, y: f32) -> Self {
        if (x - 0.5).abs() < 0.25 && (y - 0.5).abs() < 0.25 {
            return Self::Swap;
        }
        let (_, direction, before) = [
            (x, Direction::Right, true),
            (1. - x, Direction::Right, false),
            (y, Direction::Down, true),
            (1. - y, Direction::Down, false),
        ]
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
        Self::Side { direction, before }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Node {
    Pane {
        id: u64,
        session: Option<u64>,
    },
    Split {
        id: u64,
        direction: Direction,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Layout {
    pub(crate) root: Node,
    pub(crate) focused: u64,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            root: Node::Pane {
                id: 1,
                session: None,
            },
            focused: 1,
        }
    }
}

impl Node {
    pub(crate) fn panes(&self) -> Vec<(u64, Option<u64>)> {
        match self {
            Self::Pane { id, session } => vec![(*id, *session)],
            Self::Split { first, second, .. } => {
                first.panes().into_iter().chain(second.panes()).collect()
            }
        }
    }

    pub(crate) fn find_mut(&mut self, target: u64) -> Option<&mut Self> {
        if self.id() == target {
            return Some(self);
        }
        match self {
            Self::Split { first, second, .. } => {
                first.find_mut(target).or_else(|| second.find_mut(target))
            }
            _ => None,
        }
    }

    pub(crate) fn minimum_size(&self) -> (f32, f32) {
        match self {
            Self::Pane { .. } => (MIN_WIDTH, MIN_HEIGHT),
            Self::Split {
                direction,
                first,
                second,
                ..
            } => {
                let (aw, ah) = first.minimum_size();
                let (bw, bh) = second.minimum_size();
                match direction {
                    Direction::Right => (aw + bw + DIVIDER, ah.max(bh)),
                    Direction::Down => (aw.max(bw), ah + bh + DIVIDER),
                }
            }
        }
    }

    pub(crate) fn sizes(&self, width: f32, height: f32) -> Option<(f32, f32)> {
        let Self::Split {
            direction,
            ratio,
            first,
            second,
            ..
        } = self
        else {
            return None;
        };
        let a = first.minimum_size();
        let b = second.minimum_size();
        let (total, min_a, min_b) = match direction {
            Direction::Right => (width - DIVIDER, a.0, b.0),
            Direction::Down => (height - DIVIDER, a.1, b.1),
        };
        let total = total.max(min_a + min_b);
        let first = (total * ratio).clamp(min_a, total - min_b);
        Some((first, total - first))
    }

    pub(crate) fn moved(
        &self,
        source: u64,
        target: u64,
        landing: Landing,
        split_id: u64,
    ) -> Option<Self> {
        if source == target {
            return None;
        }
        let mut tree = self.clone();
        let source_node = tree.find_mut(source)?.clone();
        let target_node = tree.find_mut(target)?.clone();
        if !matches!(source_node, Self::Pane { .. }) || !matches!(target_node, Self::Pane { .. }) {
            return None;
        }
        match landing {
            Landing::Swap => {
                fn swap(node: &mut Node, a: &Node, b: &Node) {
                    match node {
                        Node::Pane { .. } if node == a => *node = b.clone(),
                        Node::Pane { .. } if node == b => *node = a.clone(),
                        Node::Split { first, second, .. } => {
                            swap(first, a, b);
                            swap(second, a, b);
                        }
                        Node::Pane { .. } => {}
                    }
                }
                swap(&mut tree, &source_node, &target_node);
            }
            Landing::Side { direction, before } => {
                tree.remove(source)?;
                let (first, second) = if before {
                    (source_node, target_node)
                } else {
                    (target_node, source_node)
                };
                *tree.find_mut(target)? = Self::Split {
                    id: split_id,
                    direction,
                    ratio: 0.5,
                    first: Box::new(first),
                    second: Box::new(second),
                };
            }
        }
        Some(tree)
    }

    pub(crate) fn id(&self) -> u64 {
        match self {
            Self::Pane { id, .. } | Self::Split { id, .. } => *id,
        }
    }

    fn visit_rects(&self, rect: Rect, visit: &mut impl FnMut(&Self, Rect)) {
        visit(self, rect);
        if let Self::Split {
            direction,
            first,
            second,
            ..
        } = self
        {
            let (x, y, w, h) = rect;
            let (a, b) = self.sizes(w, h).unwrap();
            match direction {
                Direction::Right => {
                    first.visit_rects((x, y, a, h), visit);
                    second.visit_rects((x + a + DIVIDER, y, b, h), visit);
                }
                Direction::Down => {
                    first.visit_rects((x, y, w, a), visit);
                    second.visit_rects((x, y + a + DIVIDER, w, b), visit);
                }
            }
        }
    }

    pub(crate) fn rect(&self, target: u64, width: f32, height: f32) -> Option<Rect> {
        let mut found = None;
        self.visit_rects((0., 0., width, height), &mut |node, rect| {
            if node.id() == target {
                found = Some(rect);
            }
        });
        found
    }

    pub(crate) fn neighbor(
        &self,
        pane: u64,
        side: PaneSide,
        width: f32,
        height: f32,
    ) -> Option<u64> {
        let (x, y, w, h) = self.rect(pane, width, height)?;
        let mut neighbor = None;
        let mut best = 0.;
        self.visit_rects((0., 0., width, height), &mut |node, (xx, yy, ww, hh)| {
            let Self::Pane { id, .. } = node else { return };
            let gap = match side {
                PaneSide::Left => x - (xx + ww),
                PaneSide::Right => xx - (x + w),
                PaneSide::Up => y - (yy + hh),
                PaneSide::Down => yy - (y + h),
            };
            let overlap = match side.axis() {
                Direction::Right => (y + h).min(yy + hh) - y.max(yy),
                Direction::Down => (x + w).min(xx + ww) - x.max(xx),
            };
            if (gap - DIVIDER).abs() < 0.01 && overlap > best {
                neighbor = Some(*id);
                best = overlap;
            }
        });
        neighbor
    }

    pub(crate) fn bordering_splits(&self, pane: u64) -> Option<[Option<u64>; 4]> {
        fn visit(node: &Node, pane: u64, mut edges: [Option<u64>; 4]) -> Option<[Option<u64>; 4]> {
            match node {
                Node::Pane { id, .. } => (*id == pane).then_some(edges),
                Node::Split {
                    id,
                    direction,
                    first,
                    second,
                    ..
                } => {
                    let start = if *direction == Direction::Right { 0 } else { 2 };
                    let mut first_edges = edges;
                    first_edges[start + 1] = Some(*id);
                    edges[start] = Some(*id);
                    visit(first, pane, first_edges).or_else(|| visit(second, pane, edges))
                }
            }
        }
        visit(self, pane, [None; 4])
    }

    pub(crate) fn resize(&mut self, split: u64, position: f32, total: f32) {
        let Some(Self::Split {
            ratio,
            direction,
            first,
            second,
            ..
        }) = self.find_mut(split)
        else {
            return;
        };
        let (a, b) = (first.minimum_size(), second.minimum_size());
        let (min_a, min_b) = match direction {
            Direction::Right => (a.0, b.0),
            Direction::Down => (a.1, b.1),
        };
        if total >= min_a + min_b {
            *ratio = position.clamp(min_a, total - min_b) / total;
        }
    }

    fn remove(&mut self, target: u64) -> Option<u64> {
        let Self::Split { first, second, .. } = self else {
            return None;
        };
        if matches!(first.as_ref(), Self::Pane { id, .. } if *id == target) {
            let sibling = second.as_ref().clone();
            let focus = sibling.panes()[0].0;
            *self = sibling;
            return Some(focus);
        }
        if matches!(second.as_ref(), Self::Pane { id, .. } if *id == target) {
            let sibling = first.as_ref().clone();
            let focus = sibling.panes().last().unwrap().0;
            *self = sibling;
            return Some(focus);
        }
        first.remove(target).or_else(|| second.remove(target))
    }
}

impl Layout {
    pub(crate) fn split(
        &mut self,
        target: u64,
        direction: Direction,
        split_id: u64,
        pane_id: u64,
    ) -> bool {
        let Some(node @ Node::Pane { .. }) = self.root.find_mut(target) else {
            return false;
        };
        *node = Node::Split {
            id: split_id,
            direction,
            ratio: 0.5,
            first: Box::new(node.clone()),
            second: Box::new(Node::Pane {
                id: pane_id,
                session: None,
            }),
        };
        self.focused = pane_id;
        true
    }

    pub(crate) fn close(&mut self, target: u64) -> bool {
        let Some(neighbor) = self.root.remove(target) else {
            return false;
        };
        if self.focused == target {
            self.focused = neighbor;
        }
        true
    }

    /// Reassign node IDs and discard stale or duplicate sessions from saved layouts.
    pub(crate) fn normalize(&mut self, valid_sessions: &[u64]) -> u64 {
        fn visit(
            node: &mut Node,
            next: &mut u64,
            valid: &[u64],
            seen: &mut std::collections::HashSet<u64>,
            focused: u64,
            restored_focus: &mut Option<u64>,
        ) {
            let id = *next;
            *next += 1;
            match node {
                Node::Pane { id: old, session } => {
                    if *old == focused && restored_focus.is_none() {
                        *restored_focus = Some(id);
                    }
                    *old = id;
                    if session
                        .is_some_and(|session| !valid.contains(&session) || !seen.insert(session))
                    {
                        *session = None;
                    }
                }
                Node::Split {
                    id: old,
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    *old = id;
                    *ratio = if ratio.is_finite() {
                        ratio.clamp(0.05, 0.95)
                    } else {
                        0.5
                    };
                    visit(first, next, valid, seen, focused, restored_focus);
                    visit(second, next, valid, seen, focused, restored_focus);
                }
            }
        }
        let mut next = 1;
        let mut focused = None;
        visit(
            &mut self.root,
            &mut next,
            valid_sessions,
            &mut Default::default(),
            self.focused,
            &mut focused,
        );
        self.focused = focused.unwrap_or_else(|| self.root.panes()[0].0);
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_splits_close_without_losing_sessions() {
        let mut layout = Layout::default();
        if let Node::Pane { session, .. } = &mut layout.root {
            *session = Some(100);
        }
        assert!(layout.split(1, Direction::Right, 2, 3));
        assert!(layout.split(3, Direction::Down, 4, 5));
        assert_eq!(layout.root.minimum_size(), (641., 561.));
        assert_eq!(layout.focused, 5);
        assert!(layout.close(5));
        assert_eq!(layout.focused, 3);
        assert!(layout.close(3));
        assert_eq!(
            layout.root,
            Node::Pane {
                id: 1,
                session: Some(100)
            }
        );
        assert_eq!(layout.focused, 1);
        assert!(!layout.close(1));
    }

    #[test]
    fn nested_landings_keep_pane_contents_and_recompute_the_final_rectangle() {
        let mut layout = Layout::default();
        layout.split(1, Direction::Right, 2, 3);
        layout.split(3, Direction::Down, 4, 5);
        for (id, _) in layout.root.panes() {
            let Some(Node::Pane { session, .. }) = layout.root.find_mut(id) else {
                unreachable!()
            };
            *session = Some(id + 100);
        }
        let swapped = layout.root.moved(1, 5, Landing::at(0.5, 0.5), 6).unwrap();
        assert_eq!(
            swapped.panes(),
            [(5, Some(105)), (3, Some(103)), (1, Some(101))]
        );
        let moved = layout.root.moved(1, 5, Landing::at(0.01, 0.6), 6).unwrap();
        assert_eq!(
            moved.panes(),
            [(3, Some(103)), (1, Some(101)), (5, Some(105))]
        );
        assert_eq!(moved.rect(1, 1201., 801.), Some((0., 401., 600., 400.)));
        assert!(layout.root.moved(1, 1, Landing::Swap, 6).is_none());
        assert!(layout.root.moved(1, 2, Landing::Swap, 6).is_none());
        assert_eq!(
            layout.root.bordering_splits(5),
            Some([Some(2), None, Some(4), None])
        );
        assert_eq!(
            moved.bordering_splits(1),
            Some([None, Some(6), Some(4), None])
        );
        assert_eq!(
            moved.bordering_splits(5),
            Some([Some(6), None, Some(4), None])
        );
    }

    #[test]
    fn keyboard_navigation_picks_touching_panes_by_shared_edge() {
        let mut layout = Layout::default();
        layout.split(1, Direction::Right, 2, 3);
        layout.split(3, Direction::Down, 4, 5);
        let tree = &mut layout.root;
        assert_eq!(tree.neighbor(1, PaneSide::Right, 1201., 901.), Some(3));
        tree.resize(4, 300., 900.);
        assert_eq!(tree.neighbor(1, PaneSide::Right, 1201., 901.), Some(5));
        assert_eq!(tree.neighbor(5, PaneSide::Left, 1201., 901.), Some(1));
        assert_eq!(tree.neighbor(5, PaneSide::Up, 1201., 901.), Some(3));
        assert_eq!(tree.neighbor(1, PaneSide::Up, 1201., 901.), None);
    }

    #[test]
    fn restoration_normalizes_missing_sessions_duplicate_ids_and_focus() {
        let mut layout = Layout {
            focused: 99,
            root: Node::Split {
                id: 1,
                direction: Direction::Right,
                ratio: f32::NAN,
                first: Box::new(Node::Pane {
                    id: 1,
                    session: Some(7),
                }),
                second: Box::new(Node::Split {
                    id: 1,
                    direction: Direction::Down,
                    ratio: 2.,
                    first: Box::new(Node::Pane {
                        id: 1,
                        session: Some(7),
                    }),
                    second: Box::new(Node::Pane {
                        id: 1,
                        session: Some(8),
                    }),
                }),
            },
        };
        assert_eq!(layout.normalize(&[7]), 6);
        assert_eq!(layout.focused, 2);
        assert_eq!(layout.root.panes(), [(2, Some(7)), (4, None), (5, None)]);
        let Node::Split { ratio, second, .. } = &layout.root else {
            panic!()
        };
        assert_eq!(*ratio, 0.5);
        let Node::Split { ratio, .. } = second.as_ref() else {
            panic!()
        };
        assert_eq!(*ratio, 0.95);
        let restored: Layout =
            serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
        assert_eq!(restored, layout);
    }

    #[test]
    fn resizing_preserves_subtree_minimums_and_uses_scrollable_dimensions() {
        let mut layout = Layout::default();
        layout.split(1, Direction::Right, 2, 3);
        layout.split(3, Direction::Right, 4, 5);
        let Node::Split { ratio, .. } = &mut layout.root else {
            panic!()
        };
        *ratio = 0.99;
        assert_eq!(layout.root.minimum_size(), (962., 280.));
        assert_eq!(layout.root.sizes(1200., 800.), Some((558., 641.)));
        assert_eq!(layout.root.sizes(400., 200.), Some((320., 641.)));
    }
}
