//! The control panel window: its events, the numbers it shows, and drawing it with egui.

use std::time::{Duration, Instant};

use winit::{
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoopProxy},
};

use crate::{
    app::{quit, UserEvent},
    gfx::stage_px,
    panel::{self, BlurStats, PanelStats, SchemeStats},
    running::{
        schedule::{IDLE_AFTER, STATS_INTERVAL},
        Running,
    },
    win,
};

/// What the egui frame leaves for painting.
struct PanelFrame {
    shapes: Vec<egui::epaint::ClippedShape>,
    pixels_per_point: f32,
    textures_delta: egui::TexturesDelta,
}

impl Running {
    /// A number in the panel changed: redraw it, at most every `STATS_INTERVAL`, and once
    /// more shortly after the activity stops so it shows "idle".
    pub(super) fn panel_stats_changed(&mut self) {
        let now = Instant::now();
        if self.panel_due.is_none() {
            self.panel_due = Some((self.last_panel_paint + STATS_INTERVAL).max(now));
        }
        self.idle_due = Some(now + IDLE_AFTER);
    }

    pub(crate) fn panel_event(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        event: WindowEvent,
    ) -> Result<(), String> {
        // egui-winit answers `RedrawRequested` with "repaint", which would redraw forever
        // (100 % CPU at idle). The draw itself is driven by our own requests only.
        if matches!(event, WindowEvent::RedrawRequested) {
            return self.render_panel(proxy);
        }
        let response = self.panel.state.on_window_event(&self.panel.window, &event);
        if response.repaint {
            self.panel.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => quit(el, "the control panel was closed"),
            WindowEvent::Resized(size) => {
                self.panel
                    .surf
                    .resize(&self.gfx.gpu.device, size.width, size.height);
                self.panel.window.request_redraw();
            }
            _ => {}
        }
        Ok(())
    }

    fn refresh_stats(&mut self) {
        let t = &self.timing;
        let active = t.last_render.is_some_and(|l| l.elapsed() < IDLE_AFTER);
        let (wx, wy) = self.window_pos();
        let resolved = self.settings.effective_glass().resolve();
        self.stats = PanelStats {
            blur: BlurStats {
                sigma_px: resolved.sigma_px,
                decimation: resolved.decimation,
                reach_px: resolved.blur_reach_px(),
                margin: resolved.margin,
                stage_px: stage_px(&self.settings),
            },
            scheme: SchemeStats {
                luma: self.scheme.luma(),
                auto_light: self.scheme.auto_light(),
                value: self.scheme.value(),
                fading: self.scheme.animating(),
            },
            fps: if active { t.ema_fps } else { 0.0 },
            interval_ms: t.interval,
            cpu_ms: t.cpu_ms,
            renders: t.renders,
            gpu: self.gfx.timer.latest(),
            demo: self.bubble.scene.demo_facts(&self.settings),
            live_stats: self.live.as_ref().map(|l| l.stats()),
            live: self.live.is_some(),
            snapshot_age: self.snap.age(),
            refresh: self.refresh,
            hotkey: self.hotkey.clone(),
            affinity_bubble: win::display_affinity(&self.bubble.window),
            affinity_panel: win::display_affinity(&self.panel.window),
            glass_size: self.settings.glass_size(),
            window_size: self.window_size(),
            window_pos: (wx, wy),
            present: Some(self.present.clone()),
        };
    }

    fn render_panel(&mut self, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        self.last_panel_paint = Instant::now();
        self.panel_due = None;
        // The last bubble frame's timestamp readback finishes only when the device is polled;
        // an idle bubble never polls again, so the panel does it (non-blocking) before it
        // reads the numbers. The panel redraws once more 350 ms after the last bubble frame.
        if self.gfx.timer.is_pending() {
            let _ = self.gfx.gpu.device.poll(wgpu::PollType::Poll);
        }
        self.refresh_stats();

        let (out, live, full) = self.run_panel_ui();
        self.paint_panel(full);
        self.apply_panel_out(out, live, proxy)
    }

    /// Runs the egui frame: the panel's controls, the platform output and the next repaint time.
    fn run_panel_ui(&mut self) -> (Option<panel::PanelOut>, bool, PanelFrame) {
        let raw = self.panel.state.take_egui_input(&self.panel.window);
        let mut out = None;
        let mut live = self.live.is_some();
        let full = {
            let (settings, defaults, stats, status) = (
                &mut self.settings,
                &self.defaults,
                &self.stats,
                self.status.as_str(),
            );
            self.panel.ctx.run_ui(raw, |ui| {
                out = Some(panel::show(
                    ui, settings, defaults, stats, status, &mut live,
                ));
            })
        };
        self.panel
            .state
            .handle_platform_output(&self.panel.window, full.platform_output);
        self.panel.repaint_at = full
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .filter(|d| *d < Duration::from_secs(3600))
            .map(|d| Instant::now() + d);
        let frame = PanelFrame {
            shapes: full.shapes,
            pixels_per_point: full.pixels_per_point,
            textures_delta: full.textures_delta,
        };
        (out, live, frame)
    }

    /// Tessellates the frame and draws it to the panel's surface.
    fn paint_panel(&mut self, frame: PanelFrame) {
        let PanelFrame {
            shapes,
            pixels_per_point,
            textures_delta,
        } = frame;
        let jobs = self.panel.ctx.tessellate(shapes, pixels_per_point);
        let device = &self.gfx.gpu.device;
        let queue = &self.gfx.gpu.queue;
        let mut textures = textures_delta;
        for (id, deltas) in textures.set.drain() {
            for delta in &deltas {
                self.panel.renderer.update_texture(device, queue, id, delta);
            }
        }
        let surf = &self.panel.surf;
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [surf.config.width, surf.config.height],
            pixels_per_point,
        };
        match surf.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let extra =
                    self.panel
                        .renderer
                        .update_buffers(device, queue, &mut encoder, &jobs, &screen);
                {
                    let mut pass = encoder
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("egui"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color {
                                        r: 0.1,
                                        g: 0.1,
                                        b: 0.1,
                                        a: 1.0,
                                    }),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        })
                        .forget_lifetime();
                    self.panel.renderer.render(&mut pass, &jobs, &screen);
                }
                queue.submit(extra.into_iter().chain([encoder.finish()]));
                queue.present(frame);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surf.reconfigure(device);
                self.panel.window.request_redraw();
            }
            _ => {}
        }
        for id in textures.free.drain() {
            self.panel.renderer.free_texture(&id);
        }
    }

    /// Applies what the controls changed: the settings, live mode and the buttons' actions.
    fn apply_panel_out(
        &mut self,
        out: Option<panel::PanelOut>,
        live: bool,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        if let Some(out) = out {
            if out.changed {
                self.apply_settings(proxy)?;
            }
            if live != self.live.is_some() {
                self.set_live(live, proxy)?;
            }
            for action in out.actions {
                self.run_action(action, proxy)?;
            }
        }
        Ok(())
    }
}
