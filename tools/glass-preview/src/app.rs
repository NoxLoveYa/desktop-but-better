//! The winit application: `UserEvent`, `App` (the event loop handler that owns `Running`), the
//! `GLASS_PREVIEW_TRACE` counters and `quit`, the one way out of the loop.

use std::{
    fmt::Display,
    time::{Duration, Instant},
};

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy},
    window::WindowId,
};

use crate::{cli::Args, click_check, log, running::Running};

#[derive(Debug)]
pub(crate) enum UserEvent {
    /// Live backdrop: a frame is waiting in the mirror (`BackdropSource::take`).
    CaptureReady,
    /// The global refresh hotkey was pressed.
    RefreshHotkey,
    /// Self-test: the probe thread of `click_check` finished.
    ClickCheckDone(click_check::Report),
}

/// Ends the event loop and records why, so that a silent exit still leaves a trace
/// (`log::exit_reason`: stderr and `out/exit.log`). Every way out of the loop goes through here.
pub(crate) fn quit(el: &ActiveEventLoop, reason: impl Display) {
    log::exit_reason(&reason.to_string());
    el.exit();
}

/// `GLASS_PREVIEW_TRACE=1`: once a second, how many events of each kind were handled.
/// Found a 100 % CPU redraw loop once; kept because idle cost is a requirement.
struct Trace {
    counts: std::collections::BTreeMap<String, u32>,
    since: Instant,
}

impl Trace {
    fn count(&mut self, what: String) {
        *self.counts.entry(what).or_default() += 1;
    }

    fn flush(&mut self) {
        if self.since.elapsed() >= Duration::from_secs(1) {
            let line: Vec<String> = self
                .counts
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            errln!("trace/s: {}", line.join(" "));
            self.counts.clear();
            self.since = Instant::now();
        }
    }
}

pub(crate) struct App {
    args: Args,
    proxy: EventLoopProxy<UserEvent>,
    run: Option<Running>,
    pub(crate) failure: Option<String>,
    trace: Option<Trace>,
}

impl App {
    pub(crate) fn new(args: Args, proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            args,
            proxy,
            run: None,
            failure: None,
            trace: std::env::var_os("GLASS_PREVIEW_TRACE").map(|_| Trace {
                counts: Default::default(),
                since: Instant::now(),
            }),
        }
    }

    fn fail(&mut self, el: &ActiveEventLoop, msg: String) {
        quit(el, format_args!("error: {msg}"));
        self.failure = Some(msg);
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_some() {
            return;
        }
        el.set_control_flow(ControlFlow::Wait);
        match Running::new(&self.args, &self.proxy, el) {
            Ok(run) => self.run = Some(run),
            Err(e) => self.fail(el, e),
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        if let Some(t) = &mut self.trace {
            t.count(format!("{event:?}"));
        }
        let Some(run) = self.run.as_mut() else {
            return;
        };
        let result = match event {
            UserEvent::CaptureReady => run.on_capture(el),
            UserEvent::RefreshHotkey => {
                run.refresh_backdrop("hotkey");
                Ok(())
            }
            UserEvent::ClickCheckDone(report) => run.on_click_check_done(el, report),
        };
        if let Err(e) = result {
            self.fail(el, e);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        if let Some(t) = &mut self.trace {
            let who = if id == run.bubble.window.id() {
                "bubble"
            } else if id == run.input.id() {
                "input"
            } else {
                "panel"
            };
            let name = format!("{event:?}");
            let kind = name.split(['(', ' ', '{']).next().unwrap_or("?");
            t.count(format!("{who}:{kind}"));
        }
        let result = if id == run.bubble.window.id() {
            run.bubble_event(el, &self.proxy, event)
        } else if id == run.input.id() {
            run.input_event(el, &self.proxy, event)
        } else if id == run.panel.window.id() {
            run.panel_event(el, &self.proxy, event)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            self.fail(el, e);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        if let Some(t) = &mut self.trace {
            t.count("about_to_wait".into());
            t.flush();
        }
        let wake = run.schedule(el, &self.proxy);
        el.set_control_flow(match wake {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}
