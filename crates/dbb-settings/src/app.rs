//! The winit application: the window, egui, the model, and the carrying out of what the UI asked for.
//!
//! Event driven: the loop sleeps until a window event, a user event (the settings file changed, the Windows theme
//! changed, a second launch, the file picker answered) or one of three deadlines (a slider write, a reload, egui's own
//! repaint request). egui-winit answers `RedrawRequested` with "repaint", which would redraw for ever, so a redraw is
//! drawn by us and asked for only when something changed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dbb_config::Settings;
use dbb_settings::{
    model::{is_dark, reset, Model},
    page::Page,
    pins,
    rows::Value,
};
use dbb_win::{
    comp::{SystemEvent, SystemSnapshot, SystemWatch},
    window::hwnd_of,
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy},
    window::{ResizeDirection, Theme, Window, WindowId},
};

use crate::gfx::{self, glass_look, Gfx, Opened, Painted};
use crate::preview::{self, Picture, Preview};
use crate::ui::{self, theme, Action, Edge, Env, Status, UiState, View};
use crate::{os, watch};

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
}

/// A slider that keeps moving is written at most this often.
const WRITE_DELAY: Duration = Duration::from_millis(60);
/// A change of the settings folder comes as a burst (temp file, rename); read the file once after it.
const RELOAD_DELAY: Duration = Duration::from_millis(80);

pub struct App {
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
        page: Option<Page>,
        secondary: bool,
        scroll_to: Option<u32>,
        open_dropdown: Option<String>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        Self { page, secondary, scroll_to, open_dropdown, proxy, run: None, failure: None }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_some() {
            return;
        }
        el.set_control_flow(ControlFlow::Wait);
        match Running::new(el, &self.proxy, self.page.unwrap_or(Page::General), self.secondary) {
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
    /// The close button was pressed: the window closes after the frame.
    quit: bool,
    /// Opened with `--monitor secondary`: never takes the focus.
    quiet: bool,

    write_due: Option<Instant>,
    reload_due: Option<Instant>,
    repaint_at: Option<Instant>,
}

impl Running {
    fn new(el: &ActiveEventLoop, proxy: &EventLoopProxy<UserEvent>, page: Page, secondary: bool) -> Result<Self, String> {
        let path = dbb_config::settings_path();
        let mut status = None;
        let settings = match path.as_deref().map(dbb_config::load) {
            Some(Ok(parsed)) => {
                for w in &parsed.warnings {
                    log::warn!("settings: {w}");
                }
                parsed.settings
            }
            Some(Err(e)) => {
                log::warn!("settings not read, showing the defaults: {e}");
                status = Some(Status { text: format!("{e}. Changes cannot be saved until the file is fixed."), error: true });
                Settings::default()
            }
            None => {
                status = Some(Status { text: "LOCALAPPDATA is not set; changes cannot be saved.".into(), error: true });
                Settings::default()
            }
        };

        let sender = Mutex::new(proxy.clone());
        let system = SystemWatch::new(move |ev| {
            if let Ok(p) = sender.lock() {
                let _ = p.send_event(UserEvent::System(ev));
            }
        })
        .map_err(|e| log::warn!("system settings watch: {e}"))
        .ok();
        let sys = system.as_ref().map_or(SystemSnapshot { advanced_effects: true, animations: true, dark_theme: true }, SystemWatch::snapshot);

        let dark = is_dark(settings.glass.scheme, sys.dark_theme);
        let appearance = settings.glass.appearance;
        let position = if secondary {
            let m = dbb_win::monitor::secondary_monitor();
            if m.is_none() {
                log::warn!("--monitor secondary: no second monitor, opening where Windows puts the window");
            }
            m.map(|m| PhysicalPosition::new(m.x + 60, m.y + 40))
        } else {
            None
        };
        let Opened { window, mut gfx } = gfx::open(el, &glass_look(appearance, !dark), dark, position)?;
        if !sys.advanced_effects {
            gfx.set_tint(true);
        }

        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(gfx.dev.gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let renderer = egui_wgpu::Renderer::new(&gfx.dev.gpu.device, gfx.format, egui_wgpu::RendererOptions::default());

        let env = Env {
            logs_dir: dbb_config::settings_dir().map(|d| d.join("logs")),
            settings_file: path.clone(),
            credits: os::find_credits(),
            glass: gfx.is_glass(),
            picking: false,
        };
        watch::spawn(proxy.clone());
        spawn_wallpaper(&window, proxy);
        window.request_redraw();
        Ok(Self {
            window,
            gfx,
            ctx,
            state,
            renderer,
            proxy: proxy.clone(),
            path,
            model: Model::new(settings),
            ui: UiState::new(page),
            status,
            env,
            system,
            sys,
            applied: (dark, appearance),
            preview: None,
            picture: None,
            quit: false,
            quiet: secondary,
            write_due: None,
            reload_due: None,
            repaint_at: None,
        })
    }

    fn window_event(&mut self, el: &ActiveEventLoop, event: WindowEvent) {
        if matches!(event, WindowEvent::RedrawRequested) {
            self.render();
            if self.quit {
                self.close(el);
            }
            return;
        }
        let response = self.state.on_window_event(&self.window, &event);
        if response.repaint {
            self.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => self.close(el),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.gfx.set_scale(scale_factor as f32),
            WindowEvent::Resized(size) => {
                self.gfx.resize(size.width, size.height);
                self.window.request_redraw();
            }
            _ => {}
        }
    }

    fn close(&mut self, el: &ActiveEventLoop) {
        self.flush();
        log::info!("settings window closed");
        crate::logger::flush();
        el.exit();
    }

    fn user_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::System(SystemEvent::AdvancedEffects(on)) => {
                self.sys.advanced_effects = on;
                self.gfx.set_tint(!on);
                self.window.request_redraw();
            }
            UserEvent::System(SystemEvent::ColorValues) => {
                if let Some(w) = &self.system {
                    self.sys = w.snapshot();
                }
                self.apply_look();
            }
            UserEvent::System(SystemEvent::Animations(_)) => {}
            UserEvent::Show(word) => {
                if let Some(page) = word.checked_sub(1).and_then(Page::from_index) {
                    self.select(page);
                }
                self.window.set_minimized(false);
                if !self.quiet {
                    self.window.focus_window();
                }
                self.window.request_redraw();
            }
            UserEvent::FileChanged => {
                self.reload_due.get_or_insert(Instant::now() + RELOAD_DELAY);
            }
            UserEvent::Picked(picked) => {
                self.env.picking = false;
                if let Some(path) = picked {
                    self.pin_program(&path);
                }
                self.window.request_redraw();
            }
            UserEvent::Wallpaper(picture) => {
                if let Some(picture) = picture {
                    if let Some(p) = self.preview.as_mut() {
                        p.set_picture(picture.clone());
                    }
                    self.picture = Some(picture);
                    self.window.request_redraw();
                }
            }
        }
    }

    /// The preview strip as a texture, drawn again only when the look, the size or the backdrop changed. `None` off the
    /// Appearance page (nothing is drawn there) and when the strip cannot be drawn.
    fn update_preview(&mut self, window_px: [u32; 2]) -> Option<egui::TextureId> {
        if self.ui.page != Page::Appearance {
            return None;
        }
        let g = &self.model.settings.glass;
        let look = preview::Look { appearance: g.appearance, opacity: g.opacity, edge_dark: g.edge_dark, light: !self.applied.0 };
        let ppp = self.window.scale_factor() as f32;
        let logical = ui::preview_size(window_px[0] as f32 / ppp);
        let picture = &self.picture;
        let gpu = &self.gfx.dev.gpu;
        let preview = self.preview.get_or_insert_with(|| {
            let mut p = Preview::new(gpu);
            if let Some(pic) = picture {
                p.set_picture(pic.clone());
            }
            p
        });
        preview.update(gpu, &mut self.renderer, logical, ppp, look)
    }

    /// The deadlines that have come are served; the next one is returned.
    fn due(&mut self) -> Option<Instant> {
        let now = Instant::now();
        if self.write_due.is_some_and(|t| t <= now) {
            self.flush();
            self.window.request_redraw();
        }
        if self.reload_due.is_some_and(|t| t <= now) {
            self.reload();
        }
        if self.repaint_at.is_some_and(|t| t <= now) {
            self.repaint_at = None;
            self.window.request_redraw();
        }
        [self.write_due, self.reload_due, self.repaint_at].into_iter().flatten().min()
    }

    fn render(&mut self) {
        let size = self.window.inner_size();
        // Minimised: the window has a 0 client size or the 160 x 28 caption of the taskbar (egui's layout asserts on it
        // in debug builds).
        if size.width == 0 || size.height == 0 || self.window.is_minimized() == Some(true) {
            return;
        }
        self.repaint_at = None;
        let pal = theme::palette(self.applied.0);
        let preview = self.update_preview([size.width, size.height]);
        let raw = self.state.take_egui_input(&self.window);
        let mut actions = Vec::new();
        let full = {
            let view = View { settings: &self.model.settings, pal, status: self.status.as_ref(), env: &self.env, preview };
            let ui_state = &mut self.ui;
            self.ctx.run_ui(raw, |ui| ui::show(ui, ui_state, &view, &mut actions))
        };
        self.state.handle_platform_output(&self.window, full.platform_output);

        let mut again = false;
        match full.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay) {
            Some(d) if d.is_zero() => again = true,
            Some(d) if d < Duration::from_secs(3600) => self.repaint_at = Some(Instant::now() + d),
            _ => {}
        }
        let jobs = self.ctx.tessellate(full.shapes, full.pixels_per_point);
        let clear = if self.gfx.is_glass() {
            wgpu::Color::TRANSPARENT
        } else {
            let c = pal.page;
            wgpu::Color { r: f64::from(c.r()) / 255.0, g: f64::from(c.g()) / 255.0, b: f64::from(c.b()) / 255.0, a: 1.0 }
        };
        if self.gfx.paint(&mut self.renderer, &jobs, full.textures_delta, full.pixels_per_point, clear) == Painted::Again {
            again = true;
        }
        again |= !actions.is_empty();
        for action in actions {
            self.perform(action);
        }
        if again {
            self.window.request_redraw();
        }
    }

    fn select(&mut self, page: Page) {
        if self.ui.page != page {
            self.ui.page = page;
            self.ui.confirm_reset = false;
            self.status = self.status.take().filter(|s| s.error);
        }
    }

    fn set_status(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        if error {
            log::warn!("{text}");
        }
        self.status = Some(Status { text, error });
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Close => self.quit = true,
            Action::Minimise => self.window.set_minimized(true),
            Action::DragWindow => {
                let _ = self.window.drag_window();
            }
            Action::ResizeWindow(edge) => {
                let _ = self.window.drag_resize_window(match edge {
                    Edge::North => ResizeDirection::North,
                    Edge::South => ResizeDirection::South,
                    Edge::East => ResizeDirection::East,
                    Edge::West => ResizeDirection::West,
                    Edge::NorthEast => ResizeDirection::NorthEast,
                    Edge::NorthWest => ResizeDirection::NorthWest,
                    Edge::SouthEast => ResizeDirection::SouthEast,
                    Edge::SouthWest => ResizeDirection::SouthWest,
                });
            }
            Action::Select(page) => self.select(page),
            Action::Change { key, value, urgent } => self.change(key, value, urgent),
            Action::SetPins(list) => self.change("dock.pinned", Value::Pins(list), true),
            Action::AddPin => self.pick_program(),
            Action::OpenLogs => {
                if let Some(dir) = self.env.logs_dir.clone() {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Err(e) = os::open_path(&dir) {
                        self.set_status(e, true);
                    }
                }
            }
            Action::OpenSettingsFile => self.open_settings_file(),
            Action::OpenCredits => {
                if let Some(Err(e)) = self.env.credits.as_deref().map(os::open_path) {
                    self.set_status(e, true);
                }
            }
            Action::RestoreTaskbar => match os::run_dbb(&["--restore"]) {
                Ok(()) => self.set_status("Asked dbb to restore the Windows taskbar.", false),
                Err(e) => self.set_status(format!("Could not restore the taskbar: {e}"), true),
            },
            Action::ResetSettings => self.reset(),
        }
    }

    /// A control changed a key: the window shows it at once and the file follows (at once, or within `WRITE_DELAY` while
    /// a slider keeps moving).
    fn change(&mut self, key: &'static str, value: Value, urgent: bool) {
        if key == "start_at_signin" {
            // The Run entry is the guard's: dbb.exe writes it. The file only mirrors it, so it changes only when that worked.
            let Value::Bool(on) = value else { return };
            if let Err(e) = os::run_dbb(&["--autostart", if on { "on" } else { "off" }]) {
                self.set_status(format!("Could not change start at sign-in: {e}"), true);
                return;
            }
        }
        if !self.model.change(key, value) {
            return;
        }
        let due = Instant::now() + if urgent { Duration::ZERO } else { WRITE_DELAY };
        self.write_due = Some(self.write_due.map_or(due, |d| d.min(due)));
        if key.starts_with("glass.") {
            self.apply_look();
        }
    }

    /// Writes the queued edits to `settings.json`.
    fn flush(&mut self) {
        self.write_due = None;
        if self.model.queue.is_empty() {
            return;
        }
        let Some(path) = self.path.clone() else { return };
        match self.model.flush(&path) {
            Ok(()) => {
                if self.status.as_ref().is_some_and(|s| s.error) {
                    self.status = None;
                }
            }
            Err(e) => self.set_status(format!("Could not save: {e}"), true),
        }
        self.apply_look();
    }

    /// The file changed under us (the shell wrote a key, or somebody edited it): show it.
    fn reload(&mut self) {
        self.reload_due = None;
        let Some(path) = self.path.clone() else { return };
        if !self.model.queue.is_empty() {
            self.reload_due = Some(Instant::now() + RELOAD_DELAY);
            return;
        }
        match self.model.reload(&path) {
            Ok(changed) => {
                if self.status.as_ref().is_some_and(|s| s.error) {
                    self.status = None;
                    self.window.request_redraw();
                }
                if changed {
                    self.apply_look();
                    self.window.request_redraw();
                }
            }
            Err(e) => log::warn!("settings not read: {e}"),
        }
    }

    /// The window's own glass follows `glass.scheme` and `glass.appearance` (opacity is left out: a window at 0 cannot be
    /// used to put it back).
    fn apply_look(&mut self) {
        let dark = is_dark(self.model.settings.glass.scheme, self.sys.dark_theme);
        let appearance = self.model.settings.glass.appearance;
        if (dark, appearance) == self.applied {
            return;
        }
        self.applied = (dark, appearance);
        self.gfx.set_look(&glass_look(appearance, !dark), dark);
        self.window.set_theme(Some(if dark { Theme::Dark } else { Theme::Light }));
        self.ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        self.window.request_redraw();
    }

    fn open_settings_file(&mut self) {
        self.flush();
        let Some(path) = self.path.clone() else { return };
        // A first start has no file yet: write an empty object so there is something to open (the defaults need no keys).
        if !path.exists() {
            if let Err(e) = dbb_config::atomic_write(&path, "{}\n") {
                self.set_status(format!("Could not prepare settings.json: {e}"), true);
            }
        }
        if path.is_file() {
            if let Err(e) = os::open_path(&path) {
                self.set_status(e, true);
            }
        }
    }

    fn reset(&mut self) {
        self.flush();
        let Some(path) = self.path.clone() else { return };
        let _ = std::fs::copy(&path, path.with_extension("json.bak"));
        match dbb_config::update(&path, reset) {
            Ok(settings) => {
                self.model.settings = settings;
                self.apply_look();
                self.set_status("Settings are back to their defaults.", false);
            }
            Err(e) => self.set_status(format!("Could not reset: {e}"), true),
        }
    }

    fn pick_program(&mut self) {
        if self.env.picking {
            return;
        }
        let owner = hwnd_of(&*self.window).map_or(0, |h| h.0 as isize);
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new().name("file-picker".into()).spawn(move || {
            let picked = os::pick_program(owner);
            let _ = proxy.send_event(UserEvent::Picked(picked));
        });
        match spawned {
            Ok(_) => self.env.picking = true,
            Err(e) => self.set_status(format!("Could not open the file picker: {e}"), true),
        }
    }

    fn pin_program(&mut self, path: &std::path::Path) {
        let pin = pins::pin_from_path(&path.to_string_lossy());
        let mut list = self.model.settings.dock.pinned.clone();
        if pins::add(&mut list, pin) {
            self.change("dock.pinned", Value::Pins(list), true);
        } else {
            self.set_status("That app is already pinned.", false);
        }
    }
}

/// Reads a crop of the wallpaper of the window's monitor on a worker thread (decoding a large picture takes a while) and
/// sends it for the preview strip. Without a monitor or a readable picture the preview keeps its sample backdrop.
fn spawn_wallpaper(window: &Window, proxy: &EventLoopProxy<UserEvent>) {
    let Some(m) = window.current_monitor() else { return };
    let (p, s) = (m.position(), m.size());
    let rect = dbb_win::backdrop::Rect { left: p.x, top: p.y, right: p.x + s.width as i32, bottom: p.y + s.height as i32 };
    let proxy = proxy.clone();
    let spawned = std::thread::Builder::new().name("wallpaper".into()).spawn(move || {
        // The aspect of the strip at the default window size (about 606 by 70 points).
        let size = [1280u32, 148];
        let picture = match dbb_win::wallpaper::crop(rect, size, 0.6) {
            Ok(rgba) => Some(Picture { rgba, size }),
            Err(e) => {
                log::info!("preview wallpaper: {e}");
                None
            }
        };
        let _ = proxy.send_event(UserEvent::Wallpaper(picture));
    });
    if let Err(e) = spawned {
        log::warn!("wallpaper thread: {e}");
    }
}
