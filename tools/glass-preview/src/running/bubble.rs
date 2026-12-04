//! The bubble and input windows: their events, the wheel resize, and drawing and presenting one
//! bubble frame (with the scheme fade follow-up).

use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use dbb_win::input::cursor_pos;
use winit::{
    dpi::PhysicalSize,
    event::{ElementState, InnerSizeWriter, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
};

use crate::{
    app::{quit, UserEvent},
    click_check,
    gfx::window_size,
    running::{selftest::snapshot::SnapPhase, Drag, FrameRec, Running},
    settings::Card,
    win,
};

impl Running {
    pub(crate) fn bubble_event(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        event: WindowEvent,
    ) -> Result<(), String> {
        // The bubble takes no mouse or keyboard input (it is click-through); the glass's input
        // arrives at the input window, see `input_event`.
        match event {
            WindowEvent::CloseRequested => quit(el, "the bubble window was closed"),
            WindowEvent::Resized(_) => {
                self.sync_bubble_size();
                self.follow_input_window();
                self.follow_bubble(proxy)?;
                self.bubble.window.request_redraw();
            }
            WindowEvent::Moved(_) => {
                self.follow_input_window();
                self.follow_bubble(proxy)?;
                self.panel_stats_changed();
            }
            WindowEvent::ScaleFactorChanged {
                mut inner_size_writer,
                ..
            } => self.keep_window_size(&mut inner_size_writer),
            WindowEvent::RedrawRequested => {
                self.render_bubble();
            }
            _ => {}
        }
        Ok(())
    }

    /// The window's size is in device pixels whatever the monitor's scale: when the system
    /// wants to rescale it for another monitor (`WM_DPICHANGED`), the answer is the size the
    /// settings ask for.
    fn keep_window_size(&self, writer: &mut InnerSizeWriter) {
        let want = window_size(&self.settings);
        if let Err(e) = writer.request_inner_size(PhysicalSize::new(want[0], want[1])) {
            errln!("scale factor change: cannot keep the window size: {e}");
        }
    }

    /// Input window: the drag, the wheel and the keys. Only the glass shape can be hit, so
    /// everything here happens on the glass.
    pub(crate) fn input_event(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        event: WindowEvent,
    ) -> Result<(), String> {
        match event {
            WindowEvent::CloseRequested => quit(el, "the input window was closed"),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                if let Some(snap) = &mut self.snapshot {
                    if matches!(snap.phase, SnapPhase::Escape { .. }) {
                        snap.phase = SnapPhase::Done;
                        outln!("escape check: PASS (Escape pressed over the glass reached the input window and quit the app)");
                    }
                }
                quit(el, "Esc key")
            }
            WindowEvent::ScaleFactorChanged {
                mut inner_size_writer,
                ..
            } => self.keep_window_size(&mut inner_size_writer),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    if let (Some((cx, cy)), Ok(origin)) =
                        (cursor_pos(), self.bubble.window.outer_position())
                    {
                        self.bubble.drag = Some(Drag {
                            grab: (cx - origin.x, cy - origin.y),
                            moved: false,
                        });
                    }
                    click_check::GLASS_PRESSES.fetch_add(1, Ordering::SeqCst);
                }
                ElementState::Released => {
                    if let Some(drag) = self.bubble.drag.take() {
                        let at = self.glass_centre();
                        if let Some(audit) = self.click_audit.as_mut() {
                            audit.centre_at_release = Some(at);
                        }
                        self.end_drag(drag.moved);
                    }
                    click_check::GLASS_RELEASES.fetch_add(1, Ordering::SeqCst);
                }
            },
            WindowEvent::CursorMoved { .. } => {
                let mut move_to = None;
                if let (Some(drag), Some((cx, cy))) = (&mut self.bubble.drag, cursor_pos()) {
                    let target = (cx - drag.grab.0, cy - drag.grab.1);
                    let now = self.bubble.window.outer_position().ok().map(|p| (p.x, p.y));
                    if now != Some(target) {
                        drag.moved = true;
                        move_to = Some(target);
                    }
                }
                if let Some(target) = move_to {
                    self.place_bubble(target, None);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 120.0) as f32,
                };
                self.wheel_resize(notches, proxy)?;
                let size = self.settings.glass.size_px;
                if let Some(audit) = self.click_audit.as_mut() {
                    audit.glass_after_wheel.get_or_insert(size);
                }
                click_check::GLASS_WHEELS.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
        Ok(())
    }

    /// Mouse wheel: 5 % per notch, both sizes and the corner radius together.
    fn wheel_resize(
        &mut self,
        notches: f32,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        if notches == 0.0 {
            return Ok(());
        }
        let factor = 1.05f32.powf(notches);
        let g = &mut self.settings.glass;
        let clamp = |v: f32, lo: f32, hi: f32| v.clamp(lo, hi).round();
        let (w, h) = (
            clamp(g.size_px[0] * factor, 40.0, 1200.0),
            clamp(g.size_px[1] * factor, 24.0, 800.0),
        );
        if [w, h] == g.size_px {
            return Ok(());
        }
        let applied = w / g.size_px[0];
        g.size_px = [w, h];
        g.corner_radius_px = (g.corner_radius_px * applied).round().clamp(0.0, 400.0);
        self.apply_settings(proxy)
    }

    /// Draws and presents one bubble frame. `false` when nothing was presented (not shown yet,
    /// resize in flight, no backdrop, swap chain not ready).
    ///
    /// A running scheme cross-fade advances here whether or not the frame could be drawn, and
    /// whatever the outcome it is owed a follow-up (`fade_follow_up`), so it always ends.
    pub(super) fn render_bubble(&mut self) -> bool {
        self.sync_bubble_size();
        self.advance_scheme_fade();
        let drawn = self.draw_bubble();
        match fade_follow_up(self.scheme.animating(), drawn) {
            FadeFollowUp::Nothing => self.fade_due = None,
            FadeFollowUp::RedrawNow => {
                self.fade_due = None;
                self.bubble.window.request_redraw();
            }
            FadeFollowUp::RedrawSoon => {
                self.fade_due = Some(Instant::now() + FADE_RETRY);
            }
        }
        drawn
    }

    fn draw_bubble(&mut self) -> bool {
        let scene = &self.bubble.scene;
        if !self.shown
            || !scene.fits(&self.settings)
            || !(scene.has_backdrop() || self.settings.card != Card::Off)
        {
            // Not shown yet, resize in flight, or nothing captured yet: the next event redraws.
            if self.frame_log.is_some() {
                errln!(
                    "bubble render skipped: shown={} fits={} backdrop={} scene={:?} window={:?}",
                    self.shown,
                    scene.fits(&self.settings),
                    scene.has_backdrop(),
                    scene.size,
                    self.window_size()
                );
            }
            return false;
        }
        // The layers demo brings its GPU state up to date here (a no-op for the plain look).
        // The plan decides which passes the frame has, so this comes before the pass names.
        if let Err(e) = self.bubble.scene.prepare(&self.gfx, &self.settings) {
            errln!("bubble render skipped: {e}");
            return false;
        }
        let scene = &self.bubble.scene;
        let surf = &self.bubble.surf;
        let frame = match surf.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surf.reconfigure(&self.gfx.gpu.device);
                self.bubble.window.request_redraw();
                return false;
            }
            other => {
                // Occluded, timeout or a validation error: not presentable right now (for
                // instance just after the window was shown). One-shot retry, not a spin.
                if self.frame_log.is_some() {
                    errln!("bubble frame skipped: {}", surface_state(&other));
                }
                self.bubble_retry = Some(Instant::now() + Duration::from_millis(100));
                return false;
            }
        };
        self.bubble_retry = None;
        let started = Instant::now();
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let timer = &self.gfx.timer;
        let names = scene.pass_names(&self.settings);
        let ts = timer.begin(names.len());
        let (frame_gen, blur) = (
            scene.gen,
            names.iter().any(|n| n.starts_with("blur H")),
        );
        let mut encoder = self
            .gfx
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        scene.encode(&mut encoder, &view, &self.settings, ts);
        if ts.is_some() {
            timer.resolve(&mut encoder, names.len());
        }
        self.gfx.gpu.queue.submit([encoder.finish()]);
        self.gfx.gpu.queue.present(frame);
        if ts.is_some() {
            timer.after_submit(names.iter());
        }
        let _ = self.gfx.gpu.device.poll(wgpu::PollType::Poll);

        let now = Instant::now();
        let t = &mut self.timing;
        t.cpu_ms = started.elapsed().as_secs_f32() * 1000.0;
        if let Some(last) = t.last_render {
            let dt = (now - last).as_secs_f32();
            t.interval = dt * 1000.0;
            if dt < 0.25 && dt > 0.0 {
                let fps = 1.0 / dt;
                t.ema_fps = if t.ema_fps == 0.0 {
                    fps
                } else {
                    t.ema_fps * 0.8 + fps * 0.2
                };
            } else {
                t.ema_fps = 0.0;
            }
        }
        t.last_render = Some(now);
        t.renders += 1;
        let n = t.renders;
        if self.frame_log.is_some() {
            let rec = FrameRec {
                n,
                at: now,
                gen: frame_gen,
                blur,
                hides: win::HIDE_CALLS.load(std::sync::atomic::Ordering::SeqCst),
                cloaked: win::is_cloaked(&self.bubble.window),
                visible: win::is_visible(&self.bubble.window),
            };
            let keep_all = self.drop_test.is_some();
            if let Some(log) = self.frame_log.as_mut() {
                if !keep_all && log.len() >= 4096 {
                    log.clear(); // trace mode only: never grow without bound
                }
                log.push(rec);
            }
        }
        self.panel_stats_changed();
        self.snapshot_on_render();
        true
    }
}

/// How soon a frame that could not be drawn is tried again while a scheme fade is running.
const FADE_RETRY: Duration = Duration::from_millis(16);

/// What a bubble frame attempt owes the scheme cross-fade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FadeFollowUp {
    /// No fade is running: the bubble is idle again (no timer, no request).
    Nothing,
    /// A frame was drawn and the fade goes on: ask for the next one (the display paces it).
    RedrawNow,
    /// The fade goes on but nothing was drawn (resize in flight, no backdrop, swap chain not
    /// ready): a one-shot deadline, not a spin, so the fade still reaches its end.
    RedrawSoon,
}

fn fade_follow_up(fading: bool, drawn: bool) -> FadeFollowUp {
    match (fading, drawn) {
        (false, _) => FadeFollowUp::Nothing,
        (true, true) => FadeFollowUp::RedrawNow,
        (true, false) => FadeFollowUp::RedrawSoon,
    }
}

fn surface_state(s: &wgpu::CurrentSurfaceTexture) -> &'static str {
    match s {
        wgpu::CurrentSurfaceTexture::Success(_) => "success",
        wgpu::CurrentSurfaceTexture::Suboptimal(_) => "suboptimal",
        wgpu::CurrentSurfaceTexture::Timeout => "timeout",
        wgpu::CurrentSurfaceTexture::Occluded => "occluded",
        wgpu::CurrentSurfaceTexture::Outdated => "outdated",
        wgpu::CurrentSurfaceTexture::Lost => "lost",
        wgpu::CurrentSurfaceTexture::Validation => "validation error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_glass::SchemeState;

    use crate::settings;

    #[test]
    fn a_running_fade_always_owes_a_follow_up() {
        // Idle: nothing, whatever happened.
        assert_eq!(fade_follow_up(false, true), FadeFollowUp::Nothing);
        assert_eq!(fade_follow_up(false, false), FadeFollowUp::Nothing);
        // Fading and a frame was drawn: the next frame is requested.
        assert_eq!(fade_follow_up(true, true), FadeFollowUp::RedrawNow);
        // Fading and the frame was skipped (no backdrop, resize in flight): a deadline, so the
        // fade is not stuck, and not an immediate redraw, so it does not spin.
        assert_eq!(fade_follow_up(true, false), FadeFollowUp::RedrawSoon);
    }

    #[test]
    fn a_fade_that_is_never_drawn_still_ends_through_the_follow_up_loop() {
        // The loop of `render_bubble` with every frame skipped: advance, then ask what is owed.
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        s.measure(0.9);
        s.retarget(settings::SchemeMode::Auto, t0);
        s.measure(0.1);
        s.retarget(settings::SchemeMode::Auto, t0);
        let mut now = t0;
        let mut attempts = 0;
        loop {
            s.advance(now);
            match fade_follow_up(s.animating(), false) {
                FadeFollowUp::Nothing => break,
                FadeFollowUp::RedrawSoon => now += FADE_RETRY,
                FadeFollowUp::RedrawNow => unreachable!("nothing was drawn"),
            }
            attempts += 1;
            assert!(attempts < 100, "the fade never ended");
        }
        assert_eq!(s.value(), 0.0);
        // 250 ms at 16 ms per retry: about 16 attempts, bounded, not a spin.
        assert!((14..=18).contains(&attempts), "{attempts}");
    }
}
