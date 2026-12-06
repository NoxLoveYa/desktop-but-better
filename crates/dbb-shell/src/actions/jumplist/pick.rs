//! Which task opens a new window, and which tasks belong to an app. Pure.

use super::read::resolve_title;
use super::Task;

fn is_private(s: &str) -> bool {
    s.contains("private") || s.contains("incognito") // "inprivate" holds "private"
}

/// A private, incognito or InPrivate task, by its (resolved) title or its arguments: never picked, whatever else it says.
fn is_private_task(title: &str, args: Option<&str>) -> bool {
    is_private(&title.to_lowercase()) || args.is_some_and(|a| is_private(&a.to_lowercase()))
}

fn title_asks_for_new_window(title: &str) -> bool {
    let t = title.to_lowercase();
    t.contains("new window") || t.contains("new browser window")
}

fn args_ask_for_new_window(args: &str) -> bool {
    let a = args.trim().to_lowercase();
    a.contains("new-window") || a == "-browser"
}

fn normal_path(p: &str) -> String {
    p.trim().replace('/', "\\").to_lowercase()
}

fn runnable(t: &Task) -> bool {
    t.path.as_deref().is_some_and(|p| !p.is_empty())
        || t.aumid.as_deref().is_some_and(|a| !a.is_empty())
}

/// The task's AUMID, trimmed (`None`: it has none).
fn task_aumid(t: &Task) -> Option<&str> {
    t.aumid.as_deref().map(str::trim).filter(|a| !a.is_empty())
}

/// The tasks of the app. Those with its AUMID (compared without case), when they start nothing else than the app: no
/// path, or the app's image. Else those that start its image, unless they belong to another AUMID (a web app that has
/// its own AUMID does not get the browser's tasks, which start the same image). A task whose AUMID is set when the app
/// has none belongs to another app too.
fn tasks_of_app<'a>(tasks: &'a [Task], aumid: Option<&str>, image: Option<&str>) -> Vec<&'a Task> {
    let aumid = aumid.map(str::trim).filter(|a| !a.is_empty());
    let image = image.map(normal_path).filter(|p| !p.is_empty());
    let by_aumid: Vec<&Task> = tasks
        .iter()
        .filter(|t| runnable(t))
        .filter(|t| {
            aumid
                .zip(task_aumid(t))
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        })
        .filter(
            |t| match t.path.as_deref().filter(|p| !p.trim().is_empty()) {
                None => true,
                Some(p) => image.as_deref() == Some(normal_path(p).as_str()),
            },
        )
        .collect();
    if !by_aumid.is_empty() {
        return by_aumid;
    }
    tasks
        .iter()
        .filter(|t| runnable(t))
        .filter(|t| task_aumid(t).is_none_or(|b| aumid.is_some_and(|a| a.eq_ignore_ascii_case(b))))
        .filter(|t| {
            image
                .as_deref()
                .zip(t.path.as_deref())
                .is_some_and(|(i, p)| i == normal_path(p))
        })
        .collect()
}

/// The task that opens a new window of the app: a title that says "new window" (or "new browser window"), else
/// arguments that say it. A private, incognito or InPrivate task (by its title or its arguments) is never picked.
///
/// The titles are read as stored: `resolve` turns an indirect one (`@{...}`, `ms-resource:`) into text, and is asked
/// only for the tasks of this app, not for every task of every jump list.
pub(super) fn pick_new_window<'a>(
    tasks: &'a [Task],
    aumid: Option<&str>,
    image: Option<&str>,
    resolve: impl Fn(&str) -> Option<String>,
) -> Option<&'a Task> {
    let mine: Vec<(&Task, String)> = tasks_of_app(tasks, aumid, image)
        .into_iter()
        .map(|t| (t, resolve_title(t.title.clone(), &resolve)))
        .filter(|(t, title)| !is_private_task(title, t.args.as_deref()))
        .collect();
    mine.iter()
        .find(|(_, title)| title_asks_for_new_window(title))
        .or_else(|| {
            mine.iter()
                .find(|(t, _)| t.args.as_deref().is_some_and(args_ask_for_new_window))
        })
        .map(|(t, _)| *t)
}
