//! GPU time per pass of a window's frames, under `DBB_TRACE` only (docs/gpu-pass.md). A [`Timing`] exists only while
//! tracing is on, so an untraced frame has no query set, no resolve copy and no device poll.

use std::sync::Arc;

use dbb_glass::{wgpu, Gpu, PassTimer, Scene};

use crate::trace::gpu as report;

/// The timer of one window and what it logged last.
pub(super) struct Timing {
    timer: PassTimer,
    /// A readback was started and not collected yet.
    pending: bool,
    /// The window (`HWND` as an integer) the numbers are filed under; 0 until the owner says.
    window: isize,
    /// The plan last described in the log: its pass labels and canvas.
    described: Option<(Vec<String>, [u32; 2])>,
}

impl Timing {
    pub(super) fn new(gpu: &Gpu) -> Self {
        Self {
            timer: PassTimer::new(gpu, "dbb-shell frame timestamps"),
            pending: false,
            window: 0,
            described: None,
        }
    }

    pub(super) fn set_window(&mut self, window: isize) {
        self.window = window;
    }

    /// Before a frame: looks (never waits) for the readback of the one before, and files its pass times.
    pub(super) fn collect(&mut self, gpu: &Gpu) {
        if !self.pending {
            return;
        }
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        if !self.timer.is_pending() {
            self.pending = false;
            let times: Vec<(Arc<str>, f64)> = self.timer.latest();
            report::pass_times(self.window, &times);
        }
    }

    /// Records the frame's passes into `encoder`, with timestamps when the previous readback is done. `true` when this
    /// frame is timed: the caller then calls [`started`](Self::started) after its submit.
    pub(super) fn encode(
        &self,
        scene: &Scene,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
    ) -> bool {
        let passes = scene.passes().len();
        let timestamps = self.timer.begin(passes);
        scene.encode_layer(encoder, view, timestamps);
        if timestamps.is_some() {
            self.timer.resolve(encoder, passes);
        }
        timestamps.is_some()
    }

    /// After the submit of a timed frame: starts the readback.
    pub(super) fn started(&mut self, scene: &Scene) {
        self.timer
            .after_submit(scene.passes().iter().map(String::as_str));
        self.pending = true;
    }

    /// A frame was presented: counted, and the plan written to the log when it changed.
    pub(super) fn presented(&mut self, scene: &Scene, canvas: [u32; 2], copied: bool) {
        report::present(self.window, canvas, copied);
        let labels = scene.passes();
        if self
            .described
            .as_ref()
            .is_some_and(|(l, c)| l == labels && *c == canvas)
        {
            return;
        }
        let sizes = scene.pass_sizes();
        let list = labels
            .iter()
            .zip(&sizes)
            .map(|(l, s)| format!("{l} {s}"))
            .collect::<Vec<_>>()
            .join(", ");
        log::info!(
            "trace gpu window {:#x}: canvas {}x{}, {} passes: {list}",
            self.window,
            canvas[0],
            canvas[1],
            labels.len()
        );
        self.described = Some((labels.to_vec(), canvas));
    }
}
