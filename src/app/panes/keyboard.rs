use super::*;
use crate::panes::PaneSide;
use gpui_kit::point;

impl Workspace {
    pub(in crate::app) fn neighboring_pane(&self, side: PaneSide) -> Option<u64> {
        if self.inactive_panes.is_empty()
            || self.settings.is_some()
            || self.mobile_access.pairing_visible
            || self.mobile_access.provider_prompt.is_some()
            || self.pane_gesture.is_some()
        {
            return None;
        }
        let root = &self.pane_layout.root;
        let bounds = self.pane_bounds.get(&root.id())?.get();
        root.neighbor(
            self.pane_layout.focused,
            side,
            bounds.size.width.into(),
            bounds.size.height.into(),
        )
    }

    pub(in crate::app) fn focus_neighboring_pane(
        &mut self,
        side: PaneSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.neighboring_pane(side) else {
            return false;
        };
        self.activate_pane(target, cx);
        self.focus_pane_content(window, cx);
        let root = &self.pane_layout.root;
        let bounds = self.pane_bounds[&root.id()].get();
        if let Some((x, y, width, height)) =
            root.rect(target, bounds.size.width.into(), bounds.size.height.into())
        {
            let viewport = self.pane_scroll.bounds().size;
            let offset = self.pane_scroll.offset();
            let reveal = |origin: f32, extent: f32, view: f32, offset: f32| {
                offset.clamp(
                    (view - origin - extent).min(-origin),
                    (view - origin - extent).max(-origin),
                )
            };
            self.pane_scroll.set_offset(point(
                px(reveal(x, width, viewport.width.into(), offset.x.into())),
                px(reveal(y, height, viewport.height.into(), offset.y.into())),
            ));
        }
        true
    }
}
