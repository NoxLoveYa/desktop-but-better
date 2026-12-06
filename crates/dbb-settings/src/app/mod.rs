//! The winit application: the window, egui, the model, and the carrying out of what the UI asked for.
//!
//! Event driven: the loop sleeps until a window event, a user event (the settings file changed, the Windows theme
//! changed, a second launch, the file picker answered) or one of three deadlines (a slider write, a reload, egui's own
//! repaint request). egui-winit answers `RedrawRequested` with "repaint", which would redraw for ever, so a redraw is
//! drawn by us and asked for only when something changed.

mod actions;
mod frame;
mod launch;
mod presets;
mod running;

pub use launch::run;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{model::Model, page::Page};
use dbb_win::comp::{SystemEvent, SystemSnapshot, SystemWatch};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy},
    window::{Window, WindowId},
};

use crate::gfx::Gfx;
use crate::glass::{Glass, WindowMsg};
use crate::os::{DbbJob, DbbOutcome};
use crate::preview::{Picture, Preview};
use crate::ui::{Env, Status, UiState};
use crate::{wallpaper, Flavor};

#[derive(Debug)]
pub enum UserEvent {
    /// The Windows theme or transparency setting changed (from a thread of the system).
    System(SystemEvent),
    /// A second launch: come to the front; the number is the page index plus one, 0 for no page.
    Show(usize),
    /// Something in the settings folder changed.
    FileChanged,
    /// The file picker answered.
    Picked(Option<PathBuf>),
    /// The wallpaper crop for the preview was read (`None`: it could not be).
    Wallpaper(Option<Picture>),
    /// The wallpaper or the display configuration changed (from the desktop watch thread).
    DesktopChanged,
    /// `dbb.exe` finished the job it was started for.
    Dbb(DbbJob, DbbOutcome),
    /// A message of the glass window (the hook of `glass::hooks`): minimised, size loop, z-order.
    Window(WindowMsg),
}

/// A slider that keeps moving is written at most this often (and once more when it is let go).
const WRITE_DELAY: Duration = Duration::from_millis(250);
/// A change of the settings folder comes as a burst (temp file, rename); read the file once after it.
const RELOAD_DELAY: Duration = Duration::from_millis(80);

pub struct App {
    flavor: Flavor,
    page: Option<Page>,
    /// Dev switch (`--monitor secondary`): open on the secondary monitor.
    secondary: bool,
    /// Dev switch (`--scroll-to`): scroll the page this far and keep the scroll bar shown.
    scroll_to: Option<u32>,
    /// Dev switch (`--open-dropdown`): the row key whose dropdown opens at start.
    open_dropdown: Option<String>,
    proxy: EventLoopProxy<UserEvent>,
    run: Option<Running>,
    /// Why the window could not be opened.
    pub failure: Option<String>,
}

impl App {
    pub fn new(
        flavor: Flavor,
        page: Option<Page>,
        secondary: bool,
        scroll_to: Option<u32>,
        open_dropdown: Option<String>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        Self {
            flavor,
            page,
            secondary,
            scroll_to,
            open_dropdown,
            proxy,
            run: None,
            failure: None,
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_some() {
            return;
        }
        el.set_control_flow(ControlFlow::Wait);
        match Running::new(
            el,
            self.flavor,
            &self.proxy,
            self.page.unwrap_or(Page::General),
            self.secondary,
        ) {
            Ok(mut run) => {
                if let Some(y) = self.scroll_to {
                    run.ui.scroll.dev_scroll_to(y as f32);
                }
                run.ui.dev_open = self.open_dropdown.take();
                self.run = Some(run);
            }
            Err(e) => {
                log::error!("settings window: {e}");
                self.failure = Some(e);
                el.exit();
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, event: UserEvent) {
        if let Some(run) = self.run.as_mut() {
            run.user_event(event);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(run) = self.run.as_mut().filter(|r| r.window.id() == id) {
            run.window_event(el, event);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(run) = self.run.as_mut() else { return };
        el.set_control_flow(match run.due() {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}

struct Running {
    /// Which app this is: it picks the palette (and so the skin of the plates) and the sibling exe.
    flavor: Flavor,
    /// The glass app's own parts; `None` in the classic app and when the glass window fell back to the opaque one. Before
    /// the window: its hook comes off the window before the window goes.
    glass: Option<Glass>,
    window: Arc<Window>,
    gfx: Gfx,
    ctx: egui::Context,
    state: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    proxy: EventLoopProxy<UserEvent>,

    path: Option<PathBuf>,
    model: Model,
    ui: UiState,
    status: Option<Status>,
    env: Env,

    system: Option<SystemWatch>,
    sys: SystemSnapshot,
    /// The look the window has now: dark, and `glass.appearance`.
    applied: (bool, f32),

    /// The live preview of the Appearance page, built at the first visit.
    preview: Option<Preview>,
    /// The wallpaper crop, when it has been read (kept for a preview built later).
    picture: Option<Picture>,
    /// When the next wallpaper snapshot runs (see `wallpaper`).
    wanted: wallpaper::Wanted,
    /// The monitor the last snapshot was taken of.
    snapshot_monitor: Option<dbb_win::backdrop::Rect>,
    /// Wakes the loop when the wallpaper or the display changes; ends with the window.
    _desktop_watch: Option<dbb_win::desktop_layer::watch::Watcher>,
    /// The close button was pressed: the window closes after the frame.
    quit: bool,
    /// Opened with `--monitor secondary`: never takes the focus.
    quiet: bool,

    write_due: Option<Instant>,
    reload_due: Option<Instant>,
    repaint_at: Option<Instant>,
    /// A `dbb.exe` job runs on its worker: no second one starts until it ends.
    dbb_busy: bool,
}

#[cfg(test)]
mod tests;
