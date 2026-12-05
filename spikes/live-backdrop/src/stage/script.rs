//! The scripts the stage thread runs, one step per compositor frame.

use super::*;

pub(super) fn run_script(
    hwnd: HWND,
    home: Region,
    state: &mut Progress,
    script: Script,
    cancel: &AtomicBool,
) -> Vec<RunSpan> {
    let mut spans = Vec::new();
    let cancelled = || cancel.load(Ordering::SeqCst);
    match script {
        Script::Drag {
            runs,
            steps,
            dx,
            gap,
        } => {
            PAINT.with(|p| p.borrow_mut().content = Content::Bars);
            repaint(hwnd);
            for run in 0..runs {
                let dir = if run % 2 == 0 { 1 } else { -1 };
                let start = qpc_100ns();
                for _ in 0..steps {
                    if cancelled() {
                        return spans;
                    }
                    dwm_flush();
                    state.x += dir * dx;
                    move_to(hwnd, state.x, home.y);
                    pump();
                }
                dwm_flush();
                spans.push(RunSpan {
                    start,
                    end: qpc_100ns(),
                });
                sleep_pumping(gap);
            }
        }
        Script::Anim { runs, frames, gap } => {
            for _ in 0..runs {
                let start = qpc_100ns();
                for _ in 0..frames {
                    if cancelled() {
                        return spans;
                    }
                    dwm_flush();
                    state.counter += 1;
                    set_counter(hwnd, state.counter);
                    pump();
                }
                dwm_flush();
                spans.push(RunSpan {
                    start,
                    end: qpc_100ns(),
                });
                sleep_pumping(gap);
            }
        }
        Script::AnimFor(duration) => {
            let start = qpc_100ns();
            let end_at = start + duration.as_micros() as i64 * 10;
            while qpc_100ns() < end_at && !cancelled() {
                dwm_flush();
                state.counter += 1;
                set_counter(hwnd, state.counter);
                pump();
            }
            spans.push(RunSpan {
                start,
                end: qpc_100ns(),
            });
        }
        Script::AnimRowsFor { duration, top, bottom } => {
            let start = qpc_100ns();
            let end_at = start + duration.as_micros() as i64 * 10;
            while qpc_100ns() < end_at && !cancelled() {
                dwm_flush();
                state.counter += 1;
                // Index 0 is the static colour: the animated rows cycle through 1..PALETTE_LEN.
                let index = (state.counter as usize % (PALETTE_LEN - 1) + 1) as u8;
                set_rows(hwnd, top, bottom, index);
                pump();
            }
            spans.push(RunSpan {
                start,
                end: qpc_100ns(),
            });
        }
    }
    spans
}
