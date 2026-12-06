//! The running settings window: start-up, the window and user events, the deadlines and one frame.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::{
    model::{is_dark, Model},
    page::Page,
};
use dbb_config::Settings;
use dbb_win::comp::{SystemEvent, SystemSnapshot, SystemWatch};
use winit::{
    dpi::PhysicalPosition,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoopProxy},
    window::Window,
};

use crate::gfx::{self, glass_look, Gfx, Opened};
use crate::glass::{ink::Accent, look::Look, Glass, Inputs};
use crate::ui::{theme, Env, Status, UiState};
use crate::{os, wallpaper, watch, Flavor};

use super::{Running, UserEvent, RELOAD_DELAY};

impl Running {
    pub(super) fn new(
        el: &ActiveEventLoop,
        flavor: Flavor,
        proxy: &EventLoopProxy<UserEvent>,
        page: Page,
        secondary: bool,
    ) -> Result<Self, String> {
        let path = dbb_config::settings_path();
        if let Some(path) = &path {
            // Temp files of writes a crash cut short (a live one is younger than a minute).
            dbb_config::remove_stale_temp_files(path, Duration::from_secs(60));
        }
        let (settings, warnings, status) = load_settings(path.as_deref());
        let (system, sys) = watch_system(proxy);

        let dark = is_dark(settings.glass.scheme, sys.dark_theme);
        let appearance = settings.glass.appearance;
        let position = start_position(secondary);
        let Opened { window, mut gfx } =
            gfx::open(el, flavor, &glass_look(appearance, !dark), dark, position)?;
        if !sys.advanced_effects {
            gfx.set_tint(true);
        }

        // The opaque fallback of the glass app looks like the classic window: the glass skin needs the glass.
        let skin = if gfx.is_glass() {
            flavor
        } else {
            Flavor::Classic
        };
        let (ctx, state, mut renderer) = create_egui(&window, &gfx, skin, dark);
        let glass = (skin == Flavor::Glass).then(|| {
            let inputs = glass_inputs(&settings, dark, system.as_ref(), sys.advanced_effects);
            theme::install_glass(&ctx, inputs.accent.color, inputs.accent.highlights);
            Glass::new(&window, &gfx.dev.gpu, &mut renderer, proxy, inputs)
        });

        let env = make_env(path.clone(), gfx.is_glass());
        watch::spawn(proxy.clone());
        let desktop_watch = watch_desktop(proxy);
        window.request_redraw();
        let mut me = Self {
            flavor,
            glass,
            window,
            gfx,
            ctx,
            state,
            renderer,
            proxy: proxy.clone(),
            path,
            model: Model::with_warnings(settings, &warnings),
            ui: UiState::new(page),
            status,
            env,
            system,
            sys,
            applied: (dark, appearance),
            preview: None,
            picture: None,
            wanted: wallpaper::Wanted::default(),
            snapshot_monitor: None,
            _desktop_watch: desktop_watch,
            quit: false,
            quiet: secondary,
            write_due: None,
            reload_due: None,
            repaint_at: None,
            dbb_busy: false,
        };
        me.start(page, dark);
        Ok(me)
    }

    /// What the first frame needs besides the fields: the glass app's sprite, made for the real size and scale of the
    /// window (which `gfx::open` did not know), and the data of the page that opens first.
    fn start(&mut self, page: Page, dark: bool) {
        if self.glass.is_some() {
            let look = self.sprite_look(dark, self.applied.1);
            self.gfx.set_look(&look, dark);
        }
        if page == Page::Appearance {
            self.wanted.request();
            self.start_wallpaper();
        }
        if page == Page::Presets {
            self.reload_presets();
        }
    }

    /// Starts the wallpaper snapshot when one is due and the Appearance page is shown.
    pub(super) fn start_wallpaper(&mut self) {
        if !self
            .wanted
            .start(self.ui.page == Page::Appearance, Instant::now())
        {
            return;
        }
        match wallpaper::monitor_rect(&self.window) {
            Some(rect) => {
                self.snapshot_monitor = Some(rect);
                wallpaper::spawn(rect, &self.proxy);
            }
            None => self.wanted.finished(),
        }
    }

    /// The window moved: a snapshot of another monitor is wanted when it is now on one.
    fn check_monitor(&mut self) {
        let now = wallpaper::monitor_rect(&self.window);
        if now.is_some() && now != self.snapshot_monitor {
            self.wanted.request();
            self.start_wallpaper();
        }
    }

    pub(super) fn window_event(&mut self, el: &ActiveEventLoop, event: WindowEvent) {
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
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.gfx.set_scale(scale_factor as f32);
                self.wanted.request();
                self.start_wallpaper();
            }
            WindowEvent::Moved(_) => self.check_monitor(),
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

    pub(super) fn user_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::System(SystemEvent::AdvancedEffects(on)) => {
                self.sys.advanced_effects = on;
                self.gfx.set_tint(!on);
                if let Some(glass) = self.glass.as_mut() {
                    glass.set_effects(on);
                }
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
            UserEvent::Dbb(job, outcome) => {
                self.dbb_done(job, outcome);
                self.window.request_redraw();
            }
            UserEvent::DesktopChanged => {
                self.wanted.changed(Instant::now());
                self.start_wallpaper();
            }
            UserEvent::Window(msg) => {
                // Option B follows the window by itself; P5's refraction pauses its source on `paused`.
                if let Some(glass) = self.glass.as_mut() {
                    if glass.facts.apply(msg) {
                        log::debug!(
                            "glass window {:?}: paused = {}",
                            glass.facts,
                            glass.facts.paused()
                        );
                    }
                }
            }
            UserEvent::Wallpaper(picture) => {
                self.wanted.finished();
                self.start_wallpaper();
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

    /// The deadlines that have come are served; the next one is returned.
    pub(super) fn due(&mut self) -> Option<Instant> {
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
        if self.wanted.settle_at().is_some_and(|t| t <= now) {
            self.start_wallpaper();
        }
        [
            self.write_due,
            self.reload_due,
            self.repaint_at,
            self.wanted.settle_at(),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// Reads `settings.json` (`dbb_config::load` logs the warnings); what could not be read becomes a status line and the
/// defaults. The warnings come back too: they name the keys the file holds with a bad value.
fn load_settings(path: Option<&std::path::Path>) -> (Settings, Vec<String>, Option<Status>) {
    let mut status = None;
    let mut warnings = Vec::new();
    let settings = match path.map(dbb_config::load) {
        Some(Ok(parsed)) => {
            warnings = parsed.warnings;
            parsed.settings
        }
        Some(Err(e)) => {
            log::warn!("settings not read, showing the defaults: {e}");
            status = Some(Status {
                text: format!("{e}. Changes cannot be saved until the file is fixed."),
                error: true,
            });
            Settings::default()
        }
        None => {
            status = Some(Status {
                text: "LOCALAPPDATA is not set; changes cannot be saved.".into(),
                error: true,
            });
            Settings::default()
        }
    };
    (settings, warnings, status)
}

/// What the glass app draws from `settings` in the scheme `dark`; `system` gives the Windows accent, `effects` says
/// whether Windows' transparency effects are on.
pub(super) fn glass_inputs(
    settings: &Settings,
    dark: bool,
    system: Option<&SystemWatch>,
    effects: bool,
) -> Inputs {
    Inputs {
        look: Look::of(&settings.glass, dark),
        accent: Accent::resolve(&settings.accent, system.and_then(SystemWatch::accent)),
        effects,
    }
}

fn make_env(settings_file: Option<std::path::PathBuf>, glass: bool) -> Env {
    Env {
        logs_dir: dbb_config::settings_dir().map(|d| d.join("logs")),
        settings_file,
        credits: os::find_credits(),
        glass,
        picking: false,
    }
}

/// Watches the Windows theme and transparency settings; their state now.
fn watch_system(proxy: &EventLoopProxy<UserEvent>) -> (Option<SystemWatch>, SystemSnapshot) {
    let sender = Mutex::new(proxy.clone());
    let system = SystemWatch::new(move |ev| {
        if let Ok(p) = sender.lock() {
            let _ = p.send_event(UserEvent::System(ev));
        }
    })
    .map_err(|e| log::warn!("system settings watch: {e}"))
    .ok();
    let sys = system.as_ref().map_or(
        SystemSnapshot {
            advanced_effects: true,
            animations: true,
            dark_theme: true,
        },
        SystemWatch::snapshot,
    );
    (system, sys)
}

/// Where the window opens: on the second monitor with `--monitor secondary`, else where Windows puts it.
fn start_position(secondary: bool) -> Option<PhysicalPosition<i32>> {
    let position = if secondary {
        let m = dbb_win::monitor::secondary_monitor();
        if m.is_none() {
            log::warn!(
                "--monitor secondary: no second monitor, opening where Windows puts the window"
            );
        }
        m.map(|m| PhysicalPosition::new(m.x + 60, m.y + 40))
    } else {
        None
    };
    position
}

/// The egui context, its winit state and its wgpu renderer.
fn create_egui(
    window: &Window,
    gfx: &Gfx,
    flavor: Flavor,
    dark: bool,
) -> (egui::Context, egui_winit::State, egui_wgpu::Renderer) {
    let ctx = egui::Context::default();
    theme::install(&ctx, flavor);
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let state = egui_winit::State::new(
        ctx.clone(),
        egui::ViewportId::ROOT,
        window,
        Some(window.scale_factor() as f32),
        window.theme(),
        Some(gfx.dev.gpu.device.limits().max_texture_dimension_2d as usize),
    );
    let renderer = egui_wgpu::Renderer::new(
        &gfx.dev.gpu.device,
        gfx.format,
        egui_wgpu::RendererOptions::default(),
    );
    (ctx, state, renderer)
}

/// Wakes the loop when the wallpaper or the display changes.
fn watch_desktop(
    proxy: &EventLoopProxy<UserEvent>,
) -> Option<dbb_win::desktop_layer::watch::Watcher> {
    let desktop_proxy = proxy.clone();
    let desktop_watch = dbb_win::desktop_layer::watch::spawn(move |_| {
        let _ = desktop_proxy.send_event(UserEvent::DesktopChanged);
    })
    .map_err(|e| log::warn!("desktop watch: {e}"))
    .ok();
    desktop_watch
}
