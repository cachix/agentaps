use super::{Quit, Workspace};
use crate::desktop_control::{Request, WindowCommand};
use gpui_kit::{AnyWindowHandle, App, Application, Context, Entity, MenuItem, Window, actions};
use gpui_tray::{Icon, Tray};
use std::{cell::Cell, rc::Rc};

#[cfg(target_os = "linux")]
mod niri;

actions!(tray, [ToggleWindow, AcknowledgeCompletions]);

pub(super) struct StatusTray {
    tray: Tray,
    normal: Icon,
    completed: Icon,
    count: Rc<Cell<usize>>,
}

impl StatusTray {
    fn new(cx: &mut App) -> anyhow::Result<Self> {
        let (normal, completed) = icons()?;
        let count = Rc::new(Cell::new(0));
        let menu_count = count.clone();
        let tray = Tray::builder()
            .icon(normal.clone())
            .tooltip("Agentaps")
            .on_activate(ToggleWindow)
            .menu(move |_| {
                vec![
                    MenuItem::action("Show / Hide Agentaps", ToggleWindow),
                    MenuItem::action("Acknowledge Completions", AcknowledgeCompletions)
                        .disabled(menu_count.get() == 0),
                    MenuItem::separator(),
                    MenuItem::action("Quit Agentaps", Quit),
                ]
            })
            .build(cx)?;
        Ok(Self {
            tray,
            normal,
            completed,
            count,
        })
    }

    fn update(&mut self, count: usize, cx: &mut App) -> gpui_tray::Result<()> {
        let previous = self.count.get();
        if previous == count {
            return Ok(());
        }
        if (count == 0) != (previous == 0) {
            self.tray.set_icon(
                if count == 0 {
                    self.normal.clone()
                } else {
                    self.completed.clone()
                },
                cx,
            )?;
        }
        let tooltip = match count {
            0 => "Agentaps".to_owned(),
            1 => "Agentaps: 1 completed session".to_owned(),
            count => format!("Agentaps: {count} completed sessions"),
        };
        self.tray.set_tooltip(Some(tooltip), cx)?;
        self.count.set(count);
        if let Err(error) = self.tray.refresh_menu(cx) {
            self.count.set(previous);
            return Err(error);
        }
        Ok(())
    }
}

fn icons() -> anyhow::Result<(Icon, Icon)> {
    const SIZE: u32 = 36;
    let logo = image::load_from_memory(include_bytes!("../../assets/packaging/icon.png"))?
        .resize_exact(SIZE, SIZE, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let mut badged = logo.clone();
    for (x, y, pixel) in badged.enumerate_pixels_mut() {
        let distance = (x as i32 - 28).pow(2) + (y as i32 - 7).pow(2);
        if distance <= 49 {
            *pixel = if distance <= 25 {
                image::Rgba([95, 231, 127, 255])
            } else {
                image::Rgba([20, 36, 26, 255])
            };
        }
    }
    let make_icon = |pixels: image::RgbaImage| {
        let icon = Icon::from_rgba(pixels.into_raw(), SIZE, SIZE);
        #[cfg(target_os = "macos")]
        let icon = icon.scale_factor(2.0);
        icon.build()
    };
    Ok((make_icon(logo)?, make_icon(badged)?))
}

pub(super) fn application() -> Application {
    let application = gpui_kit::application();
    #[cfg(target_os = "macos")]
    application.on_reopen(|cx| {
        if let Some(window) = cx.windows().first().copied() {
            let _ = run_command(window, WindowCommand::Show, cx);
        }
    });
    application
}

pub(super) fn initialize(
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    requests: Option<async_channel::Receiver<Request>>,
    cx: &mut App,
) {
    cx.on_action(move |_: &ToggleWindow, cx| {
        // A menu action can be dispatched with the active window checked out.
        cx.defer(move |cx| {
            if let Err(error) = run_command(handle, WindowCommand::Toggle, cx) {
                eprintln!("Could not toggle Agentaps: {error}");
            }
        });
    });
    let weak_workspace = workspace.downgrade();
    cx.on_action(move |_: &AcknowledgeCompletions, cx| {
        let _ = weak_workspace.update(cx, |workspace, cx| workspace.acknowledge_completions(cx));
    });
    if let Some(requests) = requests {
        cx.spawn(async move |cx| {
            while let Ok(request) = requests.recv().await {
                let result = cx.update(|cx| run_command(handle, request.command, cx));
                let _ = request.reply.send(result);
            }
        })
        .detach();
    }
    match StatusTray::new(cx) {
        Ok(tray) => workspace.update(cx, |workspace, _| workspace.tray = Some(tray)),
        Err(error) => eprintln!("Could not create Agentaps tray icon: {error}"),
    }
}

impl Workspace {
    pub(super) fn acknowledge_completions(&mut self, cx: &mut Context<Self>) {
        self.pending_completions.clear();
        self.update_tray(cx);
    }

    pub(super) fn update_tray(&mut self, cx: &mut Context<Self>) {
        if let Some(tray) = &mut self.tray
            && let Err(error) = tray.update(self.pending_completions.len(), cx)
        {
            eprintln!("Could not update Agentaps tray icon: {error}");
        }
    }
}

fn run_command(
    handle: AnyWindowHandle,
    command: WindowCommand,
    cx: &mut App,
) -> Result<(), String> {
    handle
        .update(cx, |_, window, cx| change_visibility(window, command, cx))
        .map_err(|error| error.to_string())?
}

pub(super) fn show_window(window: &Window, cx: &mut App) {
    if let Err(error) = change_visibility(window, WindowCommand::Show, cx) {
        eprintln!("Could not show Agentaps: {error}");
        window.activate_window();
    }
}

#[cfg(target_os = "macos")]
fn change_visibility(window: &Window, command: WindowCommand, cx: &mut App) -> Result<(), String> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let raw = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
    let RawWindowHandle::AppKit(handle) = raw.as_raw() else {
        return Err("Agentaps has no AppKit window".into());
    };
    // GPUI owns the NSView and this callback runs on the AppKit thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().ok_or("Agentaps has no native window")?;
    if command == WindowCommand::Toggle && native.isVisible() && !native.isMiniaturized() {
        cx.hide();
    } else {
        cx.activate(true);
        if native.isMiniaturized() {
            cx.foreground_executor()
                .spawn(async move { native.deminiaturize(None) })
                .detach();
        }
        window.activate_window();
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn change_visibility(window: &Window, command: WindowCommand, _: &mut App) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{IsIconic, IsWindowVisible, SW_HIDE, SW_SHOW, ShowWindowAsync},
    };

    let raw = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
    let RawWindowHandle::Win32(handle) = raw.as_raw() else {
        return Err("Agentaps has no Win32 window".into());
    };
    // The GPUI window owns this HWND for the duration of the call.
    let native = HWND(handle.hwnd.get() as _);
    unsafe {
        let visible = IsWindowVisible(native).as_bool();
        if command == WindowCommand::Toggle && visible && !IsIconic(native).as_bool() {
            let _ = ShowWindowAsync(native, SW_HIDE);
        } else {
            if !visible {
                let _ = ShowWindowAsync(native, SW_SHOW);
            }
            window.activate_window();
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn change_visibility(window: &Window, command: WindowCommand, _: &mut App) -> Result<(), String> {
    let can_minimize = window.window_controls().minimize;
    let visible = window.is_visible();
    #[cfg(target_os = "linux")]
    if !can_minimize
        && let Some(socket) = std::env::var_os("NIRI_SOCKET")
        && niri::change_visibility(socket.as_ref(), command, visible)
            .map_err(|error| format!("Niri could not change window visibility: {error:#}"))?
    {
        return Ok(());
    }
    if command == WindowCommand::Toggle && visible {
        if !can_minimize {
            return Err("The window manager does not support minimizing Agentaps".into());
        }
        window.minimize_window();
    } else {
        window.activate_window();
    }
    Ok(())
}
