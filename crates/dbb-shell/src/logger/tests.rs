use super::*;

#[test]
fn info_and_above_are_flushed_debug_and_trace_are_not() {
    assert!(flushes(log::Level::Error) && flushes(log::Level::Warn) && flushes(log::Level::Info));
    assert!(!flushes(log::Level::Debug) && !flushes(log::Level::Trace));
}
