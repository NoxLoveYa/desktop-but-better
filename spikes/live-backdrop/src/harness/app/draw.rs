//! Drawing and option B: the part of the application that runs on every source wake-up.

use std::{sync::atomic::Ordering, time::Instant};

use winit::event_loop::{ActiveEventLoop, ControlFlow};

use dbb_win::{
    backdrop::{BackdropFrame, BackdropSource, Decision, FrameData},
    clock::qpc_100ns,
};

use super::App;
use crate::harness::{
    cpu::current_thread_cycles,
    glass::{Glass, RenderOutcome},
    shared::{lock, FsTransition, Shared},
};
use crate::selftest::support::analysis::count_magenta;
use crate::sources::CpuFrame;

impl App {    /// A source wake-up: draw the newest frame now, or, when the presents-per-second cap says it is
    /// too soon, ask the event loop for one wake-up at the deadline (no timer runs otherwise).
    pub(super) fn on_source_wake(&mut self, el: &ActiveEventLoop) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        match run.cap.decide(Instant::now()) {
            Decision::DrawNow => self.draw_new_frame(),
            Decision::WaitUntil(deadline) => {
                // `wake_pending` stays set: the source's further wake-ups are swallowed until the
                // draw at the deadline, which takes the newest frame.
                run.deferred = true;
                el.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        }
    }

    /// Draws a glass frame: the newest source frame first, then the current mode.
    pub(super) fn draw(&mut self) {
        self.draw_frame(false);
    }

    /// The draw for a source wake-up (or the cap's deadline): only when there is a new frame to
    /// show. A wake-up whose frame is gone (option B stopped the capture in between, or a forced
    /// draw already took it) presents nothing.
    pub(super) fn draw_new_frame(&mut self) {
        self.draw_frame(true);
    }

    pub(super) fn draw_frame(&mut self, only_if_new: bool) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        let started = current_thread_cycles();
        // A forced draw also serves a wake-up that was waiting for the cap's deadline.
        run.deferred = false;
        // Before `take`: a frame that arrives after this line queues the next wake-up.
        self.shared.wake_pending.store(false, Ordering::SeqCst);
        let mut took = false;
        if let Some(frame) = run.source.take() {
            let taking = current_thread_cycles();
            take_frame(&self.shared, &mut run.glass, &mut *run.source, frame);
            self.shared.take_cycles.fetch_add(
                current_thread_cycles().saturating_sub(taking),
                Ordering::Relaxed,
            );
            self.shared.takes.fetch_add(1, Ordering::Relaxed);
            took = true;
        }
        if only_if_new && !took {
            return;
        }
        let mode = self.shared.mode();
        for _ in 0..2 {
            match run.glass.render(mode) {
                RenderOutcome::Presented => {
                    let now = Instant::now();
                    run.cap.presented(now);
                    self.shared.glass_frames.fetch_add(1, Ordering::SeqCst);
                    if self.shared.log_presents.load(Ordering::Relaxed) {
                        lock(&self.shared.presents).push(qpc_100ns());
                    }
                    if took {
                        if let Some(index) = run.live_wait.take() {
                            finish_live_transition(&self.shared, index);
                        }
                    }
                    break;
                }
                RenderOutcome::Skipped("surface outdated") => continue,
                RenderOutcome::Skipped(why) => {
                    if run.skip_logged != Some(why) {
                        println!("glass frame skipped: {why}");
                        run.skip_logged = Some(why);
                    }
                    break;
                }
            }
        }
        if self.shared.readback.swap(false, Ordering::SeqCst) {
            *lock(&self.shared.backdrop_copy) = Some(run.glass.read_backdrop());
        }
        self.shared.draws.fetch_add(1, Ordering::Relaxed);
        self.shared.draw_cycles.fetch_add(
            current_thread_cycles().saturating_sub(started),
            Ordering::Relaxed,
        );
    }

    /// A fullscreen app started or stopped covering the bar's monitor: option B on or off. In this
    /// spike option B is "the capture is stopped and the glass keeps its last frame" (the
    /// shader over a frozen backdrop, the window title says so); the real DWM host-backdrop glass
    /// of option B belongs to the product.
    pub(super) fn on_fullscreen(&mut self, on: bool, decided_at: i64) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        if on == run.option_b {
            return;
        }
        let counters = run.source.counters();
        if on {
            run.source.suspend();
            run.option_b = true;
            run.live_wait = None;
            self.shared.option_b.store(true, Ordering::SeqCst);
            let done = qpc_100ns();
            lock(&self.shared.transitions).push(FsTransition {
                entering: true,
                decided_at,
                done_at: Some(done),
                os_frames: counters.os_frames(),
            });
            run.window
                .set_title("live-backdrop glass [OPTION B: fullscreen app, capture stopped, backdrop frozen]");
            println!(
                "OPTION B ON (fallback look: shader over the frozen last frame): capture stopped {:.1} ms after the WinEvent decision; mirror OS frames so far {}",
                (done - decided_at) as f64 / 10_000.0,
                counters.os_frames()
            );
        } else {
            let os_before = counters.os_frames();
            match run.source.resume() {
                Ok(()) => {
                    run.option_b = false;
                    self.shared.option_b.store(false, Ordering::SeqCst);
                    let mut log = lock(&self.shared.transitions);
                    log.push(FsTransition {
                        entering: false,
                        decided_at,
                        done_at: None,
                        os_frames: os_before,
                    });
                    run.live_wait = Some(log.len() - 1);
                    drop(log);
                    run.window.set_title("live-backdrop glass");
                    println!(
                        "OPTION B OFF: capture restarted {:.1} ms after the WinEvent decision; waiting for the first live frame",
                        (qpc_100ns() - decided_at) as f64 / 10_000.0
                    );
                }
                Err(e) => println!("OPTION B stays on: the source did not restart: {e}"),
            }
        }
    }
}

/// Marks the first live frame after option B as drawn.
fn finish_live_transition(shared: &Shared, index: usize) {
    let now = qpc_100ns();
    let mut log = lock(&shared.transitions);
    if let Some(t) = log.get_mut(index) {
        t.done_at = Some(now);
        println!(
            "OPTION B OFF: first live frame drawn {:.1} ms after the WinEvent decision",
            (now - t.decided_at) as f64 / 10_000.0
        );
    }
}

/// Uploads a source frame and does the bookkeeping the tests read. A GPU frame has no CPU pixels:
/// the tests that count or keep pixels read the glass's backdrop texture back (the very texture
/// the shader samples), which also proves the GPU path end to end.
pub(super) fn take_frame(
    shared: &Shared,
    glass: &mut Glass,
    source: &mut dyn BackdropSource,
    mut frame: BackdropFrame,
) {
    shared.source_frames.fetch_add(1, Ordering::SeqCst);
    shared.last_taken_seq.store(frame.seq, Ordering::SeqCst);
    // `upload` takes a GPU frame out of `frame` (the glass copies it in its next render).
    let on_gpu = matches!(frame.data, FrameData::Gpu(_));
    if !glass.upload(&mut frame) {
        println!(
            "source frame #{} has region {:?}, the glass wants {:?}: dropped",
            frame.seq,
            frame.region,
            glass.layout().region
        );
    }
    let count = shared.count_magenta.load(Ordering::SeqCst);
    let keep = shared.keep_last.load(Ordering::SeqCst);
    if count || keep {
        let read_back;
        let bgra: &[u8] = match &frame.data {
            FrameData::Cpu(b) if !on_gpu => b,
            _ => {
                read_back = glass.read_backdrop();
                &read_back
            }
        };
        if count {
            let count = count_magenta(bgra);
            let mut p = lock(&shared.purity);
            p.log.push((frame.seq, frame.captured_at, count));
            p.frames += 1;
            match p.baseline {
                None => p.baseline = Some(count),
                Some(base) => {
                    let extra = count.saturating_sub(base);
                    if extra > 0 {
                        p.frames_over += 1;
                        p.max_extra = p.max_extra.max(extra);
                    }
                }
            }
        }
        if keep {
            *lock(&shared.last_frame) = Some(CpuFrame {
                region: frame.region,
                bgra: bgra.to_vec(),
            });
        }
    }
    if !on_gpu {
        if let Some(bgra) = frame.into_bgra() {
            source.recycle(bgra);
        }
    }
}
