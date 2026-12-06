//! Which task opens a new window, and which tasks belong to an app. Pure.

use super::Task;

fn is_private(s: &str) -> bool {
    s.contains("private") || s.contains("incognito") // "inprivate" holds "private"
}

fn title_asks_for_new_window(title: &str) -> bool {
    let t = title.to_lowercase();
    (t.contains("new window") || t.contains("new browser window")) && !is_private(&t)
}

fn args_ask_for_new_window(args: &str) -> bool {
    let a = args.trim().to_lowercase();
    !is_private(&a) && (a.contains("new-window") || a == "-browser")
}

fn normal_path(p: &str) -> String {
    p.trim().replace('/', "\\").to_lowercase()
}

fn runnable(t: &Task) -> bool {
    t.path.as_deref().is_some_and(|p| !p.is_empty())
        || t.aumid.as_deref().is_some_and(|a| !a.is_empty())
}

/// The tasks of the app: those with its AUMID, else those that start its image (both compared without case).
fn tasks_of_app<'a>(tasks: &'a [Task], aumid: Option<&str>, image: Option<&str>) -> Vec<&'a Task> {
    let aumid = aumid.map(str::trim).filter(|a| !a.is_empty());
    let image = image.map(normal_path).filter(|p| !p.is_empty());
    let by_aumid: Vec<&Task> = tasks
        .iter()
        .filter(|t| runnable(t))
        .filter(|t| {
            aumid
                .zip(t.aumid.as_deref())
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b.trim()))
        })
        .collect();
    if !by_aumid.is_empty() {
        return by_aumid;
    }
    tasks
        .iter()
        .filter(|t| runnable(t))
        .filter(|t| {
            image
                .as_deref()
                .zip(t.path.as_deref())
                .is_some_and(|(i, p)| i == normal_path(p))
        })
        .collect()
}

/// The task that opens a new window of the app: a title that says "new window" (or "new browser window"), else
/// arguments that say it. A private, incognito or InPrivate task is never picked.
pub(super) fn pick_new_window<'a>(
    tasks: &'a [Task],
    aumid: Option<&str>,
    image: Option<&str>,
) -> Option<&'a Task> {
    let mine = tasks_of_app(tasks, aumid, image);
    mine.iter()
        .find(|t| title_asks_for_new_window(&t.title))
        .or_else(|| {
            mine.iter()
                .find(|t| t.args.as_deref().is_some_and(args_ask_for_new_window))
        })
        .copied()
}
