use super::{Command, Key, Pointer, Presentation, Viewport, keys::Keys};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Offscreen,
            damage::OutputDamageTracker,
            element::{
                AsRenderElements, surface::WaylandSurfaceRenderElement, utils::RescaleRenderElement,
            },
            pixman::PixmanRenderer,
            utils::{on_commit_buffer_handler, with_renderer_surface_state},
        },
    },
    desktop::{PopupKind, PopupManager, Window, WindowSurfaceType, get_popup_toplevel_coords},
    input::{
        Seat, SeatHandler, SeatState,
        keyboard::{FilterResult, Keycode},
        pointer::{AxisFrame, ButtonEvent, CursorImageStatus, MotionEvent},
    },
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        calloop::{EventLoop, Interest, Mode as IoMode, PostAction, channel, generic::Generic},
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            Client, Display, DisplayHandle, Resource,
            protocol::{wl_buffer::WlBuffer, wl_seat::WlSeat, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        buffer::BufferHandler,
        compositor::{CompositorClientState, CompositorHandler, CompositorState, with_states},
        fractional_scale::{
            FractionalScaleHandler, FractionalScaleManagerState, with_fractional_scale,
        },
        output::{OutputHandler, OutputManagerState},
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                request_data_device_client_selection, set_data_device_focus,
                set_data_device_selection,
            },
        },
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            XdgToplevelSurfaceData,
        },
        shm::{ShmHandler, ShmState},
        viewporter::ViewporterState,
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
    },
};
use std::{
    os::fd::{AsFd, OwnedFd},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::watch;

#[derive(Default)]
struct ClientState(CompositorClientState, Arc<super::launch::Mapping>);
impl smithay::reexports::wayland_server::backend::ClientData for ClientState {}

pub(super) fn run(
    commands: channel::Channel<Command>,
    updates: watch::Sender<Presentation>,
) -> anyhow::Result<()> {
    let mut display = Display::<State>::new()?;
    let handle = display.handle();
    let mut events = EventLoop::<State>::try_new()?;
    events.handle().insert_source(
        Generic::new(
            display.as_fd().try_clone_to_owned()?,
            Interest::READ,
            IoMode::Level,
        ),
        move |_, _, state| {
            display.dispatch_clients(state)?;
            Ok(PostAction::Continue)
        },
    )?;
    events
        .handle()
        .insert_source(commands, |event, (), state| match event {
            channel::Event::Msg(command) => state.handle(command),
            channel::Event::Closed => state.running = false,
        })
        .map_err(|error| anyhow::anyhow!("{}", error.error))?;
    let mut state = State::new(handle, updates)?;
    let mut last_frame = Instant::now();
    while state.running {
        let deadline =
            (last_frame + Duration::from_millis(16)).saturating_duration_since(Instant::now());
        events.dispatch(
            (state.visible && state.dirty).then_some(deadline),
            &mut state,
        )?;
        state.transfer_selection();
        state.popups.cleanup();
        if state.visible && state.dirty && last_frame.elapsed() >= Duration::from_millis(16) {
            state.paint()?;
            last_frame = Instant::now();
        }
        state.display.flush_clients()?;
    }
    Ok(())
}

struct State {
    display: DisplayHandle,
    updates: watch::Sender<Presentation>,
    compositor: CompositorState,
    shell: XdgShellState,
    foreign: XdgForeignState,
    shm: ShmState,
    seats: SeatState<Self>,
    seat: Seat<Self>,
    data: DataDeviceState,
    output: Output,
    popups: PopupManager,
    windows: Vec<(u64, Window)>,
    next_id: u64,
    viewport: Viewport,
    keys: Keys,
    renderer: PixmanRenderer,
    framebuffer: Option<smithay::reexports::pixman::Image<'static, 'static>>,
    damage: OutputDamageTracker,
    started: Instant,
    focused: bool,
    visible: bool,
    copy_mime: Option<String>,
    dirty: bool,
    running: bool,
}

impl State {
    fn new(display: DisplayHandle, updates: watch::Sender<Presentation>) -> anyhow::Result<Self> {
        let mut seats = SeatState::new();
        let mut seat = seats.new_wl_seat(&display, "Agentaps");
        seat.add_keyboard(Keys::config(), 200, 25)?;
        seat.add_pointer();
        OutputManagerState::new_with_xdg_output::<Self>(&display);
        FractionalScaleManagerState::new::<Self>(&display);
        ViewporterState::new::<Self>(&display);
        let output = Output::new(
            "Agentaps".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Agentaps".into(),
                model: "Session window".into(),
            },
        );
        output.create_global::<Self>(&display);
        smithay::wayland::shell::xdg::decoration::XdgDecorationState::new::<Self>(&display);
        let mut state = Self {
            compositor: CompositorState::new::<Self>(&display),
            foreign: XdgForeignState::new::<Self>(&display),
            shell: XdgShellState::new_with_capabilities::<Self>(&display, []),
            data: DataDeviceState::new::<Self>(&display),
            shm: ShmState::new::<Self>(&display, vec![]),
            display,
            updates,
            seats,
            seat,
            damage: OutputDamageTracker::from_output(&output),
            framebuffer: None,
            output,
            popups: PopupManager::default(),
            windows: Vec::new(),
            next_id: 1,
            viewport: Viewport::default(),
            keys: Keys::new(),
            renderer: PixmanRenderer::new()?,
            started: Instant::now(),
            focused: false,
            visible: false,
            copy_mime: None,
            dirty: false,
            running: true,
        };
        state.resize(state.viewport);
        Ok(state)
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Client(stream, mapping) => {
                let _ = self
                    .display
                    .insert_client(stream, Arc::new(ClientState(Default::default(), mapping)));
            }
            Command::Resize(viewport) => self.resize(viewport),
            Command::Visible(visible) => {
                self.visible = visible;
                self.dirty = visible;
                if !visible {
                    self.focus(false);
                }
            }
            Command::Modifiers(modifiers) => {
                if self.focused {
                    for (code, down) in self.keys.sync(modifiers) {
                        self.send_key(code, down);
                    }
                }
            }
            Command::Focus(focused) => {
                if self.focused != focused {
                    self.focus(focused);
                }
            }
            Command::Select(id) => {
                if let Some(index) = self.windows.iter().position(|(other, _)| *other == id) {
                    let selected = self.windows.remove(index);
                    self.windows.push(selected);
                    self.selection_changed();
                }
            }
            Command::Clipboard(paste) => {
                set_data_device_selection(
                    &self.display,
                    &self.seat,
                    vec![
                        "text/plain;charset=utf-8".into(),
                        "text/plain".into(),
                        "UTF8_STRING".into(),
                    ],
                    paste,
                );
            }
            Command::Close(id) => {
                if let Some(top) = self
                    .windows
                    .iter()
                    .find(|(other, _)| *other == id)
                    .and_then(|(_, w)| w.toplevel())
                {
                    top.send_close();
                }
            }
            Command::Key(id, key) if self.focused && self.active() == Some(id) => self.key(&key),
            Command::Pointer(id, event) if self.active() == Some(id) => self.pointer(event),
            Command::Key(..) | Command::Pointer(..) => {}
        }
    }

    fn active(&self) -> Option<u64> {
        self.windows.last().map(|(id, _)| *id)
    }

    fn resize(&mut self, viewport: Viewport) {
        self.viewport = viewport;
        let (w, h) = viewport.pixels();
        let mode = Mode {
            size: (w, h).into(),
            refresh: 60_000,
        };
        self.output.change_current_state(
            Some(mode),
            None,
            Some(Scale::Fractional(viewport.scale.into())),
            Some((0, 0).into()),
        );
        self.output.set_preferred(mode);
        for (_, window) in &self.windows {
            if let Some(top) = window.toplevel() {
                top.with_pending_state(|s| s.size = Some((viewport.width, viewport.height).into()));
                if top.is_initial_configure_sent() {
                    top.send_pending_configure();
                }
                with_states(top.wl_surface(), |s| {
                    with_fractional_scale(s, |f| f.set_preferred_scale(viewport.scale.into()))
                });
                for (kind, _) in PopupManager::popups_for_surface(top.wl_surface()) {
                    if let PopupKind::Xdg(popup) = kind {
                        let pos = popup.with_pending_state(|s| s.positioner);
                        if pos.reactive && popup.is_initial_configure_sent() {
                            let geometry = self.fit_popup(&popup, pos);
                            popup.with_pending_state(|s| s.geometry = geometry);
                            let _ = popup.send_pending_configure();
                        }
                    }
                }
            }
        }
        self.dirty = true;
    }

    fn transfer_selection(&mut self) {
        use std::io::Read;
        let Some(mime) = self.copy_mime.take() else {
            return;
        };
        let Ok((reader, writer)) = std::os::unix::net::UnixStream::pair() else {
            return;
        };
        if request_data_device_client_selection(&self.seat, mime, writer.into()).is_err() {
            return;
        }
        let updates = self.updates.clone();
        let version = updates.borrow().copy_version;
        let _ = reader.set_read_timeout(Some(Duration::from_secs(3)));
        std::thread::spawn(move || {
            let mut value = String::new();
            const LIMIT: u64 = 8 * 1024 * 1024;
            if reader.take(LIMIT + 1).read_to_string(&mut value).is_ok()
                && value.len() as u64 <= LIMIT
            {
                updates.send_if_modified(|view| {
                    if view.copy_version != version {
                        return false;
                    }
                    view.copied = Some(value.into());
                    true
                });
            }
        });
    }

    fn selection_changed(&mut self) {
        self.focus(self.focused);
        self.dirty = true;
        if self.windows.is_empty() {
            self.framebuffer = None;
        }
        self.publish_windows();
    }

    fn publish_windows(&self) {
        let windows = self
            .windows
            .iter()
            .filter_map(|(id, win)| {
                let top = win.toplevel()?;
                let title = with_states(top.wl_surface(), |states| {
                    let data = states
                        .data_map
                        .get::<XdgToplevelSurfaceData>()?
                        .lock()
                        .ok()?;
                    data.title
                        .clone()
                        .filter(|s| !s.is_empty())
                        .or_else(|| data.app_id.clone())
                })
                .unwrap_or_else(|| "Application".into());
                Some((*id, title))
            })
            .collect();
        self.updates.send_modify(|view| view.set_windows(windows));
    }

    fn remove_window(&mut self, index: usize) {
        let was_active = index + 1 == self.windows.len();
        let (_, window) = self.windows.remove(index);
        if was_active
            && let Some(parent) = window.toplevel().and_then(|top| top.parent())
            && let Some(index) = self
                .windows
                .iter()
                .position(|(_, w)| w.toplevel().is_some_and(|top| top.wl_surface() == &parent))
        {
            let parent = self.windows.remove(index);
            self.windows.push(parent);
        }
        self.selection_changed();
    }

    fn commit_toplevel(&mut self, top: ToplevelSurface) {
        let surface = top.wl_surface();
        let mapped = with_renderer_surface_state(surface, |s| s.buffer().is_some()) == Some(true);
        let index = self
            .windows
            .iter()
            .position(|(_, w)| w.toplevel() == Some(&top));
        match (index, mapped) {
            (None, true) => {
                let client = surface.client();
                let active_parent = self
                    .windows
                    .last()
                    .and_then(|(_, w)| w.toplevel())
                    .is_some_and(|w| top.parent().as_ref() == Some(w.wl_surface()));
                let position = if active_parent {
                    self.windows.len()
                } else {
                    self.windows.len().saturating_sub(1)
                };
                self.windows
                    .insert(position, (self.next_id, Window::new_wayland_window(top)));
                self.next_id += 1;
                self.selection_changed();
                if let Some(state) = client.as_ref().and_then(|c| c.get_data::<ClientState>()) {
                    state.1.mapped(self.next_id - 1, &self.updates);
                }
            }
            (Some(i), false) => {
                top.reset_initial_configure_sent();
                self.remove_window(i);
            }
            (None, false) if !top.is_initial_configure_sent() => {
                top.with_pending_state(|s| {
                    s.size = Some((self.viewport.width, self.viewport.height).into());
                    for edge in [
                        xdg_toplevel::State::TiledLeft,
                        xdg_toplevel::State::TiledRight,
                        xdg_toplevel::State::TiledTop,
                        xdg_toplevel::State::TiledBottom,
                    ] {
                        s.states.set(edge);
                    }
                });
                top.send_configure();
            }
            _ => {}
        }
    }

    fn fit_popup(
        &self,
        popup: &PopupSurface,
        positioner: PositionerState,
    ) -> Rectangle<i32, Logical> {
        let parent = get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        let bounds = Rectangle::new(
            (-parent.x, -parent.y).into(),
            (self.viewport.width, self.viewport.height).into(),
        );
        positioner.get_unconstrained_geometry(bounds)
    }

    fn focus(&mut self, focused: bool) {
        self.focused = focused;
        let active = self.active();
        for (id, window) in &self.windows {
            if let Some(top) = window.toplevel() {
                top.with_pending_state(|s| {
                    if focused && Some(*id) == active {
                        s.states.set(xdg_toplevel::State::Activated);
                    } else {
                        s.states.unset(xdg_toplevel::State::Activated);
                    }
                });
                if top.is_initial_configure_sent() {
                    top.send_pending_configure();
                }
            }
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            let target = self
                .windows
                .last()
                .filter(|_| focused)
                .and_then(|(_, w)| w.toplevel())
                .map(|t| t.wl_surface().clone());
            if keyboard.current_focus() != target {
                for code in self.keys.release_all() {
                    self.send_key(code, false);
                }
                keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
            }
        }
    }

    fn send_key(&mut self, code: u32, down: bool) {
        use smithay::backend::input::KeyState;
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.input::<(), _>(
                self,
                Keycode::new(code + 8),
                if down {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                },
                SERIAL_COUNTER.next_serial(),
                self.started.elapsed().as_millis() as u32,
                |_, _, _| FilterResult::Forward,
            );
        }
    }

    fn key(&mut self, key: &Key) {
        let press = self.keys.press(key);
        if let Some(map) = press.keymap
            && let Some(keyboard) = self.seat.get_keyboard()
        {
            let _ = keyboard.set_keymap_from_string(self, map);
        }
        for (code, down) in press.events {
            self.send_key(code, down);
        }
    }

    fn pointer(&mut self, event: Pointer) {
        use smithay::backend::input::{Axis, AxisSource, ButtonState};
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let time = self.started.elapsed().as_millis() as u32;
        let Some((_, window)) = self.windows.last() else {
            return;
        };
        let size = window.geometry().size;
        let fit = self.viewport.fit(size.w, size.h);
        let pos = Point::from((event.x / fit, event.y / fit));
        let under = self.windows.last().and_then(|(_, w)| {
            let origin = Point::from((0, 0)) - w.geometry().loc;
            w.surface_under(pos - origin.to_f64(), WindowSurfaceType::ALL)
                .map(|(s, at)| (s, (at + origin).to_f64()))
        });
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        match event.action {
            super::PointerAction::Button(button, down) => pointer.button(
                self,
                &ButtonEvent {
                    button,
                    state: if down {
                        ButtonState::Pressed
                    } else {
                        ButtonState::Released
                    },
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            ),
            super::PointerAction::Scroll(x, y) => pointer.axis(
                self,
                AxisFrame::new(time)
                    .source(AxisSource::Wheel)
                    .value(Axis::Horizontal, -x)
                    .value(Axis::Vertical, -y),
            ),
            super::PointerAction::Move => {}
        }
        pointer.frame(self);
    }

    fn paint(&mut self) -> anyhow::Result<()> {
        self.dirty = false;
        let Some((_, window)) = self.windows.last() else {
            return Ok(());
        };
        let (width, height) = self.viewport.pixels();
        let scale = f64::from(self.viewport.scale);
        let origin = (Point::from((0, 0)) - window.geometry().loc).to_physical_precise_round(scale);
        let elements: Vec<WaylandSurfaceRenderElement<PixmanRenderer>> =
            window.render_elements(&mut self.renderer, origin, scale.into(), 1.);
        let geometry = window.geometry().size;
        let fit = self.viewport.fit(geometry.w, geometry.h);
        let elements: Vec<_> = elements
            .into_iter()
            .map(|e| RescaleRenderElement::from_element(e, (0, 0).into(), fit))
            .collect();
        let reuse = self.framebuffer.as_ref().is_some_and(|image| {
            image.width() == width as usize && image.height() == height as usize
        });
        if !reuse {
            self.framebuffer = Some(
                self.renderer
                    .create_buffer(Fourcc::Argb8888, (width, height).into())?,
            );
        }
        let mut target = self.renderer.bind(self.framebuffer.as_mut().unwrap())?;
        let rendered = self.damage.render_output(
            &mut self.renderer,
            &mut target,
            usize::from(reuse),
            &elements,
            Color32F::BLACK,
        )?;
        if rendered.damage.is_some() {
            let framebuffer = self.framebuffer.as_ref().unwrap();
            let length = framebuffer.stride() * framebuffer.height();
            let pixels =
                unsafe { std::slice::from_raw_parts(framebuffer.data().cast::<u8>(), length) };
            let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels.to_vec())
                .ok_or_else(|| anyhow::anyhow!("Invalid Wayland framebuffer size"))?;
            self.updates.send_modify(|view| view.set_frame(image));
        }
        window.send_frame(&self.output, self.started.elapsed(), None, |_, _| {
            Some(self.output.clone())
        });
        Ok(())
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _: &WlBuffer) {}
}
impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }
    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client.get_data::<ClientState>().unwrap().0
    }
    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.output.enter(surface);
        self.popups.commit(surface);
        if let Some(top) = self
            .shell
            .toplevel_surfaces()
            .iter()
            .find(|top| top.wl_surface() == surface)
            .cloned()
        {
            self.commit_toplevel(top);
        }
        for (_, w) in &self.windows {
            w.on_commit();
        }
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
        {
            let _ = popup.send_configure();
        }
        self.dirty = true;
    }
}
impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.shm
    }
}
impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.shell
    }
    fn new_toplevel(&mut self, _: ToplevelSurface) {}
    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        let geometry = self.fit_popup(&surface, positioner);
        surface.with_pending_state(|s| s.geometry = geometry);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }
    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        let geometry = self.fit_popup(&surface, positioner);
        surface.with_pending_state(|s| {
            s.geometry = geometry;
            s.positioner = positioner;
        });
        surface.send_repositioned(token);
    }
    fn grab(&mut self, surface: PopupSurface, _: WlSeat, serial: Serial) {
        let popup = PopupKind::Xdg(surface);
        let Ok(root) = smithay::desktop::find_popup_root_surface(&popup) else {
            return;
        };
        let seat = self.seat.clone();
        let Ok(grab) = self.popups.grab_popup(root, popup, &seat, serial) else {
            return;
        };
        if let Some(k) = seat.get_keyboard() {
            k.set_focus(self, grab.current_grab(), serial);
            k.set_grab(
                self,
                smithay::desktop::PopupKeyboardGrab::new(&grab),
                serial,
            );
        }
        if let Some(p) = seat.get_pointer() {
            p.set_grab(
                self,
                smithay::desktop::PopupPointerGrab::new(&grab),
                serial,
                smithay::input::pointer::Focus::Keep,
            );
        }
    }
    fn parent_changed(&mut self, surface: ToplevelSurface) {
        if let Some(parent) = surface.parent()
            && self
                .windows
                .last()
                .and_then(|(_, w)| w.toplevel())
                .is_some_and(|top| top.wl_surface() == &parent)
            && let Some(index) = self
                .windows
                .iter()
                .position(|(_, w)| w.toplevel() == Some(&surface))
        {
            let dialog = self.windows.remove(index);
            self.windows.push(dialog);
            self.selection_changed();
        }
    }
    fn title_changed(&mut self, _: ToplevelSurface) {
        self.publish_windows();
    }
    fn app_id_changed(&mut self, _: ToplevelSurface) {
        self.publish_windows();
    }
    fn toplevel_destroyed(&mut self, top: ToplevelSurface) {
        if let Some(i) = self
            .windows
            .iter()
            .position(|(_, w)| w.toplevel() == Some(&top))
        {
            self.remove_window(i);
        }
    }
}
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as Decoration;

impl smithay::wayland::shell::xdg::decoration::XdgDecorationHandler for State {
    fn new_decoration(&mut self, top: ToplevelSurface) {
        self.request_mode(top, Decoration::ServerSide);
    }
    fn request_mode(&mut self, top: ToplevelSurface, _: Decoration) {
        top.with_pending_state(|s| s.decoration_mode = Some(Decoration::ServerSide));
        if top.is_initial_configure_sent() {
            top.send_pending_configure();
        }
    }
    fn unset_mode(&mut self, top: ToplevelSurface) {
        self.request_mode(top, Decoration::ServerSide);
    }
}

smithay::delegate_xdg_decoration!(State);

impl XdgForeignHandler for State {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.foreign
    }
}
smithay::delegate_xdg_foreign!(State);

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;
    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seats
    }
    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        set_data_device_focus(
            &self.display,
            seat,
            focused.and_then(|s| self.display.get_client(s.id()).ok()),
        );
    }
    fn cursor_image(&mut self, _: &Seat<Self>, _: CursorImageStatus) {}
}
impl OutputHandler for State {}
impl FractionalScaleHandler for State {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        with_states(&surface, |s| {
            with_fractional_scale(s, |f| f.set_preferred_scale(self.viewport.scale.into()))
        });
    }
}
impl SelectionHandler for State {
    type SelectionUserData = async_channel::Sender<OwnedFd>;
    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        if target != SelectionTarget::Clipboard || !self.focused {
            return;
        }
        self.updates.send_modify(|view| {
            view.copy_version = view.copy_version.wrapping_add(1);
            view.copied = None;
        });
        self.copy_mime = source.and_then(|s| {
            let types = s.mime_types();
            ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
                .iter()
                .find_map(|t| types.iter().find(|s| s.eq_ignore_ascii_case(t)).cloned())
        });
    }
    fn send_selection(
        &mut self,
        _: SelectionTarget,
        _: String,
        fd: OwnedFd,
        _: Seat<Self>,
        request: &Self::SelectionUserData,
    ) {
        if self.focused {
            let _ = request.try_send(fd);
        }
    }
}
impl ClientDndGrabHandler for State {}
impl ServerDndGrabHandler for State {
    fn send(&mut self, _: String, _: OwnedFd, _: Seat<Self>) {}
}
impl DataDeviceHandler for State {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data
    }
}

smithay::delegate_compositor!(State);
smithay::delegate_shm!(State);
smithay::delegate_seat!(State);
smithay::delegate_output!(State);
smithay::delegate_fractional_scale!(State);
smithay::delegate_viewporter!(State);
smithay::delegate_xdg_shell!(State);
smithay::delegate_data_device!(State);
