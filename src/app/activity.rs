use super::{Context, Window, Workspace, settings::SettingsSection};
use gpui_kit::{
    DispatchPhase, IntoElement, MouseDownEvent, MouseEvent, MouseMoveEvent, ScrollWheelEvent,
    Styled, WeakEntity,
};
use std::time::{Duration, Instant};

const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const CHECKPOINT_INTERVAL_MS: u64 = 30_000;

struct ActivePeriod {
    started: Instant,
    deadline: Instant,
}

impl ActivePeriod {
    fn elapsed(&self, now: Instant) -> Duration {
        now.min(self.deadline)
            .saturating_duration_since(self.started)
    }
}

pub(super) struct Activity {
    enabled: bool,
    before_launch: Duration,
    ended: Duration,
    active: Option<ActivePeriod>,
    checkpoint_ms: Option<u64>,
    footer_minutes: (u64, u64),
}

impl Activity {
    pub(super) fn new(enabled: bool, saved_ms: Option<u64>) -> Self {
        Self {
            enabled,
            before_launch: Duration::from_millis(saved_ms.unwrap_or_default()),
            ended: Duration::ZERO,
            active: None,
            checkpoint_ms: saved_ms,
            footer_minutes: (0, saved_ms.unwrap_or_default() / 60_000),
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, enabled: bool, now: Instant) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        if !enabled {
            self.update(now, false);
        }
        true
    }

    fn record_input(&mut self, now: Instant) -> bool {
        if !self.enabled {
            return false;
        }
        self.update(now, true);
        let started = self.active.is_none();
        self.active
            .get_or_insert(ActivePeriod {
                started: now,
                deadline: now,
            })
            .deadline = now + IDLE_TIMEOUT;
        started
    }

    fn update(&mut self, now: Instant, foreground: bool) -> bool {
        let Some(period) = self
            .active
            .take_if(|period| !foreground || now >= period.deadline)
        else {
            return false;
        };
        self.ended += period.elapsed(now);
        true
    }

    pub(super) fn is_active(&self, now: Instant) -> bool {
        self.active
            .as_ref()
            .is_some_and(|period| now < period.deadline)
    }

    pub(super) fn this_launch(&self, now: Instant) -> Duration {
        self.ended
            + self
                .active
                .as_ref()
                .map_or(Duration::ZERO, |period| period.elapsed(now))
    }

    pub(super) fn total(&self, now: Instant) -> Duration {
        self.before_launch.saturating_add(self.this_launch(now))
    }

    pub(super) fn total_ms(&self, now: Instant) -> u64 {
        u64::try_from(self.total(now).as_millis()).unwrap_or(u64::MAX)
    }

    pub(super) fn minutes(&self, now: Instant) -> (u64, u64) {
        (
            self.this_launch(now).as_secs() / 60,
            self.total(now).as_secs() / 60,
        )
    }

    pub(super) fn details(&self, now: Instant) -> String {
        let status = match (self.enabled, self.is_active(now)) {
            (false, _) => "Tracking off",
            (true, false) => "Idle",
            (true, true) => "Active",
        };
        let (launch, total) = self.minutes(now);
        let duration = |minutes: u64| format!("{} h {} m", minutes / 60, minutes % 60);
        format!(
            "Active time this launch {} · Total {} · {status}",
            duration(launch),
            duration(total)
        )
    }

    fn checkpoint_due(&self, now: Instant) -> bool {
        self.checkpoint_ms.is_some_and(|saved| {
            let unsaved = self.total_ms(now).saturating_sub(saved);
            unsaved >= CHECKPOINT_INTERVAL_MS || (unsaved > 0 && !self.is_active(now))
        })
    }

    pub(super) fn checkpoint(&mut self, total_ms: u64) {
        self.checkpoint_ms = Some(total_ms);
    }
}

impl Workspace {
    pub(super) fn set_activity_tracking(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.activity.set_enabled(enabled, Instant::now()) {
            self.persist();
            cx.notify();
        }
    }

    // Capture at the window so a scroll or drag handled by a child still counts.
    pub(super) fn activity_pointer_listener(cx: &Context<Self>) -> impl IntoElement {
        fn listen<Event: MouseEvent>(window: &mut Window, workspace: WeakEntity<Workspace>) {
            window.on_mouse_event(move |_: &Event, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = workspace.update(cx, |this, cx| this.record_activity(window, cx));
                }
            });
        }

        let workspace = cx.weak_entity();
        gpui_kit::canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                listen::<MouseDownEvent>(window, workspace.clone());
                listen::<MouseMoveEvent>(window, workspace.clone());
                listen::<ScrollWheelEvent>(window, workspace);
            },
        )
        .absolute()
    }

    pub(super) fn record_activity(&mut self, window: &Window, cx: &mut Context<Self>) {
        if window.is_window_active()
            && window.is_visible()
            && self.activity.record_input(Instant::now())
        {
            self.notify_activity(true, cx);
        }
    }

    pub(super) fn poll_activity(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let foreground = window.is_window_active() && window.is_visible();
        let status_changed = self.activity.update(now, foreground);
        let minutes = self.activity.minutes(now);
        let footer_changed = status_changed || minutes != self.activity.footer_minutes;
        self.activity.footer_minutes = minutes;
        if footer_changed || self.activity.is_active(now) {
            self.notify_activity(footer_changed, cx);
        }
        if self.activity.checkpoint_due(now) {
            self.persistence.dirty = true;
        }
    }

    pub(super) fn pause_activity_if_inactive(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || !window.is_visible() {
            self.poll_activity(window, cx);
        }
    }

    pub(super) fn save_on_exit(&mut self) {
        let now = Instant::now();
        self.activity.update(now, false);
        if self.persistence.dirty || self.activity.checkpoint_due(now) {
            self.persist();
        }
    }

    fn notify_activity(&self, footer_changed: bool, cx: &mut Context<Self>) {
        let visible = match &self.settings {
            Some(page) => page.section == SettingsSection::Activity,
            None => footer_changed && !self.sidebar_hidden,
        };
        if visible {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_window_with_no_input_stays_idle() {
        let mut activity = Activity::new(true, Some(0));
        let now = Instant::now() + IDLE_TIMEOUT * 2;
        assert!(!activity.update(now, true));
        assert!(!activity.is_active(now));
        assert_eq!(activity.total(now), Duration::ZERO);
        assert!(!activity.checkpoint_due(now));
    }

    #[test]
    fn input_extends_the_deadline_and_idle_gaps_are_excluded() {
        let mut activity = Activity::new(true, Some(0));
        let start = Instant::now();
        let second_input = start + Duration::from_secs(10);
        let deadline = second_input + IDLE_TIMEOUT;
        assert!(activity.record_input(start));
        assert!(!activity.record_input(second_input));
        assert!(activity.is_active(deadline - Duration::from_millis(1)));
        assert!(!activity.is_active(deadline));

        let resumed = deadline + Duration::from_secs(3_600);
        assert!(activity.record_input(resumed));
        assert_eq!(
            activity.this_launch(resumed + Duration::from_secs(3)),
            Duration::from_secs(73)
        );
    }

    #[test]
    fn losing_focus_ends_the_period_until_fresh_input() {
        let mut activity = Activity::new(true, Some(0));
        let start = Instant::now();
        activity.record_input(start);
        assert!(activity.update(start + Duration::from_secs(3), false));
        let refocused = start + Duration::from_secs(30);
        assert!(!activity.update(refocused, true));
        assert_eq!(activity.this_launch(refocused), Duration::from_secs(3));

        assert!(activity.record_input(refocused));
        assert_eq!(
            activity.this_launch(refocused + Duration::from_secs(5)),
            Duration::from_secs(8)
        );
    }

    #[test]
    fn saved_time_carries_over_and_checkpoints_skip_unchanged_totals() {
        let mut activity = Activity::new(true, Some(5_500));
        let start = Instant::now();
        activity.record_input(start);
        let checkpoint = start + Duration::from_millis(CHECKPOINT_INTERVAL_MS);
        assert!(!activity.checkpoint_due(checkpoint - Duration::from_millis(1)));
        assert!(activity.checkpoint_due(checkpoint));
        assert_eq!(activity.total_ms(checkpoint), 35_500);
        activity.checkpoint(activity.total_ms(checkpoint));
        assert!(!activity.checkpoint_due(checkpoint));
        let stopped = checkpoint + Duration::from_secs(1);
        activity.update(stopped, false);
        assert!(activity.checkpoint_due(stopped));
        let restored = Activity::new(true, Some(activity.total_ms(stopped)));
        assert_eq!(restored.total_ms(stopped), 36_500);
        assert_eq!(restored.this_launch(stopped), Duration::ZERO);
        assert!(!restored.checkpoint_due(stopped));
    }

    #[test]
    fn disabling_tracking_stops_the_timer_and_keeps_recorded_time() {
        let mut activity = Activity::new(true, Some(5_500));
        let start = Instant::now();
        activity.record_input(start);
        let disabled = start + Duration::from_secs(10);
        assert!(activity.set_enabled(false, disabled));
        assert!(!activity.is_active(disabled));

        let later = disabled + Duration::from_secs(600);
        assert!(!activity.record_input(later));
        assert_eq!(activity.total_ms(later), 15_500);

        assert!(activity.set_enabled(true, later));
        assert!(!activity.is_active(later));
        let resumed = later + Duration::from_secs(30);
        assert_eq!(activity.total_ms(resumed), 15_500);
        assert!(activity.record_input(resumed));
        assert_eq!(activity.total_ms(resumed + Duration::from_secs(5)), 20_500);
    }
}
