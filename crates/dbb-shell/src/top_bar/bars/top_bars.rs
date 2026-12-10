//! The entry points of [`TopBars`]: layout, settings, fronts, the wallpaper read, the clock and the status items.

use dbb_config::Settings;
use dbb_win::{
    desktop_layer,
    frame_clock::Frame,
    wallpaper::{self, Sample},
};
use windows::Win32::UI::WindowsAndMessaging::WM_TIMER;

use super::platform::{arm_clock, kill_timer, post_to_app, set_timer};
use super::present::present;
use super::{
    select, BarState, FrontView, Gdi, Geometry, GlyphPx, Reading, TopBars, WallpaperRead,
    TIMER_CLOCK, TIMER_START, TIMER_TRAY_DWELL, TIMER_WALLPAPER, WALLPAPER_CHANGED, WALLPAPER_READ,
    WALLPAPER_RESULT, WALLPAPER_RETRY_MS, WM_APP_CLOCK, WM_APP_TRAY_FRAME, WM_APP_WALLPAPER,
};
use crate::appbar::Placed;
use crate::apps::{Front, Model};
use crate::bar::window::BarWindow;
use crate::bar::Rect;
use crate::clock::{self, Locale};
use crate::monitors::MonitorDesc;
use crate::top_bar::{input, style, system};
use crate::volume;

impl TopBars {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserves the strip on `monitor`, then puts the bar window in it and draws the content.
    pub fn layout(
        &mut self,
        bar: &mut BarWindow,
        monitor: &MonitorDesc,
        settings: &Settings,
    ) -> Placed {
        // Everything of the bar is laid out at the monitor's DPI times `top_bar.scale`.
        let dpi = crate::bar::ui_dpi(monitor.dpi, settings.top_bar.scale);
        // At a small `top_bar.scale` the text keeps its minimum size, so the strip grows to hold it.
        let thickness = crate::top_bar::strip_thickness(settings.top_bar.height_px, dpi)
            .max(crate::top_bar::compose::min_strip_h(dpi, &Gdi));
        let placed = crate::bar::reserve(bar, monitor.rect, thickness, true);
        let Placed::Strip { rect: strip, .. } = placed else {
            return placed;
        };

        // A bar that was made again has new windows: what the pointer was doing on its icons (a tip up, a pop-up open) is over.
        if self
            .states
            .get(&bar.device)
            .is_some_and(|s| s.input != 0 && s.input != bar.hwnds()[1])
        {
            self.tray_leave(&bar.device);
        }
        // The bar's tray row moves on the clock of the top bars (made with the first bar).
        let (clock, motion_on) = (self.motion_clock(), self.motion_on());
        let st = self
            .states
            .entry(bar.device.clone())
            .or_insert_with(|| BarState::new(settings.top_bar.tray_expanded.get(&bar.device)));
        st.motion.attach(clock, motion_on);
        st.motion.set_speed(settings.motion.speed);
        // The monitor's refresh rate is read at the layout (a display change lays the bars out again).
        st.refresh_hz = monitor.refresh_hz;
        st.sync_limit(&bar.device, &settings.motion.fps_ratio);
        // A bar that was made again (monitor unplugged and back) has new windows: its old hover state means nothing.
        let input_hwnd = bar.hwnds()[1];
        if st.input != input_hwnd {
            st.input = input_hwnd;
            st.pointer = input::State::default();
            st.pos = None;
            st.glyphs = GlyphPx::default();
            st.tray_uploaded.clear();
        }
        st.geometry = Some(Geometry {
            window: strip,
            monitor: monitor.rect,
            strip_h: thickness,
            dpi,
        });
        self.clock_text = clock::now_text(&settings.clock, &Locale::user());
        present(
            st,
            bar,
            settings,
            &self.clock_text,
            self.fronts.get(&bar.device),
            &self.status,
        );
        // This bar's size is known now: the cover box the media model is asked for and what the item draws (the settings
        // `top_bar.media_artist`, `media_cover` and the island are read by `present` itself).
        if self.sync_media(settings) {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&bar.device),
                    &self.status,
                );
            }
        }
        arm_clock(settings);
        placed
    }

    /// A bar went away: forget it, and stop the clock timer with the last one.
    pub fn forget(&mut self, device: &str) {
        // Its icons are not under the pointer any more: a pop-up that was open is closed and a tip that was up goes.
        self.tray_leave(device);
        self.states.remove(device);
        crate::tray::rects::forget(device);
        if self.states.is_empty() {
            self.stop_volume_watch();
            kill_timer(TIMER_CLOCK);
            kill_timer(TIMER_START);
            kill_timer(TIMER_WALLPAPER);
        }
    }

    /// Draws every laid-out bar again from its state: the look, the settings or the clock changed.
    pub fn refresh(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        for bar in bars {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&bar.device),
                    &self.status,
                );
            }
        }
    }

    /// [`refresh`](Self::refresh) for the bars whose window is in `only` (a scheme that follows the backdrop changes
    /// per window: a cross-fade of one bar draws that bar only).
    pub fn refresh_of(&mut self, bars: &mut [BarWindow], settings: &Settings, only: &[isize]) {
        for bar in bars.iter_mut().filter(|b| only.contains(&b.hwnd())) {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&bar.device),
                    &self.status,
                );
            }
        }
    }

    /// `top_bar.*` or `clock.*` changed: new clock text and timer, then every bar again.
    pub fn on_settings(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        self.clock_text = clock::now_text(&settings.clock, &Locale::user());
        arm_clock(settings);
        self.refresh(bars, settings);
    }

    /// The window model's front apps or titles changed (`Delta::front`), or bars were made: every monitor takes the
    /// front app of its own (`Model::front_on`), and the bars whose front app changed are drawn again.
    pub fn sync_fronts(
        &mut self,
        bars: &mut [BarWindow],
        settings: &Settings,
        model: &Model,
        monitors: &[MonitorDesc],
    ) {
        // The tab title watcher follows the front windows (and `top_bar.window_title`).
        let fronts: Vec<Front> = monitors
            .iter()
            .filter_map(|m| model.front_on(&m.device))
            .collect();
        self.tabs.sync(
            settings.top_bar.window_title,
            &fronts,
            crate::apps::focus::front_root(),
        );
        for m in monitors {
            match self.front_of(model, &m.device) {
                Some(front) => {
                    self.fronts.insert(m.device.clone(), front);
                }
                None => {
                    self.fronts.remove(&m.device);
                }
            }
        }
        crate::trace::step("top names");
        // The bars compare what they drew with what they would draw: unchanged ones cost a comparison.
        self.refresh(bars, settings);
        crate::trace::step("top draw");
    }

    /// The names worker resolved some app names ([`crate::apps::names::WM_APP_NAMES`]): `true` when the fronts are to be
    /// synced again ([`TopBars::sync_fronts`]) so the bars show them.
    pub fn take_names(&mut self) -> bool {
        self.names.take_ready()
    }

    /// The app names the bars resolved: the launcher names its windows from them (one cache, one worker: a second
    /// cache would take answers the bars wait for).
    pub fn names_mut(&mut self) -> &mut crate::apps::names::Names {
        &mut self.names
    }

    /// The tab title worker read a title ([`crate::apps::tab_title::WM_APP_TAB_TITLE`]): `true` when the fronts are to be
    /// synced again so the bars show it.
    pub fn take_tab_titles(&mut self) -> bool {
        self.tabs.take_ready()
    }

    fn front_of(&mut self, model: &Model, device: &str) -> Option<FrontView> {
        let f = model.front_on(device)?;
        let name = self.names.name(&f.app, f.hwnd);
        let title =
            crate::apps::tab_title::title_for_bar(&f.title, self.tabs.title_of(f.hwnd)).to_string();
        Some(FrontView {
            app: f.app,
            window: f.hwnd,
            name,
            title,
        })
    }

    /// One of [`owns_message`]'s messages (`lp`: the `LPARAM` of the frame message). A frame of the clock comes back when
    /// it is the latest posted: it is acknowledged here, once.
    pub fn on_message(
        &mut self,
        msg: u32,
        wp: usize,
        lp: isize,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) -> Option<Frame> {
        match msg {
            WM_APP_TRAY_FRAME => return self.on_tray_frame(wp, lp, bars, settings),
            WM_APP_CLOCK => self.on_clock(bars, settings),
            WM_TIMER if wp == TIMER_CLOCK => self.on_clock(bars, settings),
            WM_TIMER if wp == TIMER_START => {
                kill_timer(TIMER_START);
                system::finish_start();
            }
            WM_APP_WALLPAPER if wp == WALLPAPER_CHANGED => {
                self.retries = 0;
                self.request_wallpaper();
            }
            WM_APP_WALLPAPER => self.on_wallpaper_read(bars, settings),
            WM_TIMER if wp == TIMER_WALLPAPER => {
                kill_timer(TIMER_WALLPAPER);
                self.request_wallpaper();
            }
            WM_TIMER if wp == TIMER_TRAY_DWELL => {
                kill_timer(TIMER_TRAY_DWELL);
                self.on_tray_dwell();
            }
            _ => {}
        }
        None
    }

    // --- the wallpaper behind the bars --------------------------------------------------------------------------

    /// The picture behind the bars may have changed (start, another picture, monitors, the size of a strip): a worker
    /// reads the wallpaper under every strip and posts [`WM_APP_WALLPAPER`]. One worker at a time; a request that
    /// comes while it runs makes it run again when it is done.
    pub fn request_wallpaper(&mut self) {
        if self.sampling {
            self.resample = true;
            return;
        }
        let jobs: Vec<(String, Rect, i32)> = self
            .states
            .iter()
            .filter_map(|(d, s)| s.geometry.map(|g| (d.clone(), g.monitor, g.strip_h)))
            .collect();
        if jobs.is_empty() {
            return;
        }
        self.sampling = true;
        let spawned = std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                let reads: Vec<WallpaperRead> = jobs
                    .into_iter()
                    .map(|(device, monitor, strip_h)| {
                        // The file read is cheap for a placeholder and tells `layer_luma` which file is reported.
                        let reading = select(wallpaper::sample(monitor, strip_h), |file| {
                            desktop_layer::layer_luma(monitor, strip_h, file)
                        });
                        WallpaperRead {
                            reading,
                            device,
                            monitor,
                            strip_h,
                        }
                    })
                    .collect();
                if let Ok(mut slot) = WALLPAPER_RESULT.lock() {
                    *slot = reads;
                }
                post_to_app(WM_APP_WALLPAPER, WALLPAPER_READ);
            });
        if let Err(e) = spawned {
            self.sampling = false;
            log::warn!("wallpaper worker: {e}; the bars follow the Windows theme");
        }
    }

    /// The worker finished: every bar whose layout still is the one that was read takes its ink (hysteresis against
    /// the ink in use); a wallpaper that could not be read leaves the Windows theme in charge.
    fn on_wallpaper_read(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        self.sampling = false;
        let reads = WALLPAPER_RESULT
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default();
        let mut failed = false;
        for r in reads {
            let Some(st) = self.states.get_mut(&r.device) else {
                continue;
            };
            if st
                .geometry
                .is_none_or(|g| g.monitor != r.monitor || g.strip_h != r.strip_h)
            {
                // The bar moved or changed size while the worker read: read again.
                self.resample = true;
                continue;
            }
            let ink = r.reading.luma().map(|l| style::choose(l, st.ink));
            match &r.reading {
                Reading::Layer { luma, file } => log::info!(
                    "top bar on {}: desktop layer (reported file {}), luma {luma:.3} under the strip, text {ink:?}",
                    r.device,
                    file.as_deref().unwrap_or("none")
                ),
                Reading::File(Sample::Picture { luma, path, position }) => log::info!(
                    "top bar on {}: file {} ({position:?}), luma {luma:.3} under the strip, text {ink:?}",
                    r.device,
                    path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
                ),
                Reading::File(Sample::Colour { luma }) => {
                    log::info!("top bar on {}: solid colour wallpaper, luma {luma:.3}, text {ink:?}", r.device)
                }
                Reading::File(Sample::Unavailable(why)) => {
                    failed = true;
                    log::info!("top bar on {}: wallpaper not readable ({why}); text follows the Windows theme", r.device);
                }
            }
            st.ink = ink;
        }
        if failed && self.retries == 0 {
            self.retries = 1;
            set_timer(TIMER_WALLPAPER, WALLPAPER_RETRY_MS);
        }
        if std::mem::take(&mut self.resample) {
            self.request_wallpaper();
        }
        self.refresh(bars, settings);
    }

    /// The minute (or second) turned, or the system time or locale changed: new text, redraw only if it differs, and the
    /// next one-shot timer.
    fn on_clock(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let text = clock::now_text(&settings.clock, &Locale::user());
        if text != self.clock_text {
            self.clock_text = text;
            self.refresh(bars, settings);
        }
        arm_clock(settings);
    }

    /// The volume, the mute or the devices changed (or the setting did): the speaker is chosen again, and the bars are
    /// drawn again only when it differs from the one shown.
    pub fn on_audio(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let state = dbb_win::audio::state();
        let view = (settings.top_bar.volume && state.available)
            .then(|| volume::glyph_for(state.percent(), state.muted));
        if view != self.status.volume {
            self.status.volume = view;
            self.refresh(bars, settings);
        }
    }

    /// `top_bar.display` changed: the item comes or goes at the next layout (it has no state of its own to follow).
    pub fn on_display(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        if settings.top_bar.display != self.status.display {
            self.status.display = settings.top_bar.display;
            self.refresh(bars, settings);
        }
    }

    /// The connection or the Wi-Fi signal changed (or the setting did): the glyph is chosen again, and the bars are drawn
    /// again only when it differs from the one shown.
    pub fn on_network(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let view = if settings.top_bar.network {
            crate::network::glyph_for(&dbb_win::network::state())
        } else {
            None
        };
        if view != self.status.network {
            self.status.network = view;
            self.refresh(bars, settings);
        }
    }

    /// The battery level, the power source, the energy saver or the power mode changed (or the setting did): the item is
    /// chosen again, and the bars are drawn again only when the glyph or the percentage differs from the one shown.
    pub fn on_battery(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let view = if settings.top_bar.battery {
            crate::battery::item_for(&dbb_win::power::status())
        } else {
            None
        };
        if view != self.status.battery {
            self.status.battery = view;
            self.refresh(bars, settings);
        }
    }
}
