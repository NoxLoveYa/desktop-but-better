//! The pages of the window (docs/visual-design.md 5) and the command line (`--page <name>`).

/// One page of the sidebar, in sidebar order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    General,
    Appearance,
    Presets,
    TopBar,
    Dock,
    Launcher,
    Pinned,
    Advanced,
    About,
}

impl Page {
    pub const ALL: [Page; 9] = [
        Page::General,
        Page::Appearance,
        Page::Presets,
        Page::TopBar,
        Page::Dock,
        Page::Launcher,
        Page::Pinned,
        Page::Advanced,
        Page::About,
    ];

    /// The sidebar label and the page heading.
    pub fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Appearance => "Appearance",
            Page::Presets => "Presets",
            Page::TopBar => "Top bar",
            Page::Dock => "Dock",
            Page::Launcher => "Launcher",
            Page::Pinned => "Pinned apps",
            Page::Advanced => "Advanced",
            Page::About => "About",
        }
    }

    /// The name `--page` takes.
    pub fn arg(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Appearance => "appearance",
            Page::Presets => "presets",
            Page::TopBar => "top-bar",
            Page::Dock => "dock",
            Page::Launcher => "launcher",
            Page::Pinned => "pinned",
            Page::Advanced => "advanced",
            Page::About => "about",
        }
    }

    /// A `--page` value: the names of [`arg`](Self::arg) in any case, `_` or `-`, plus a few short forms.
    pub fn from_arg(s: &str) -> Option<Page> {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "general" => Some(Page::General),
            "appearance" => Some(Page::Appearance),
            "presets" | "preset" => Some(Page::Presets),
            "top-bar" | "topbar" | "top" => Some(Page::TopBar),
            "dock" => Some(Page::Dock),
            "launcher" | "start" => Some(Page::Launcher),
            "pinned" | "pinned-apps" | "pins" => Some(Page::Pinned),
            "advanced" => Some(Page::Advanced),
            "about" => Some(Page::About),
            _ => None,
        }
    }

    /// Position in [`ALL`](Self::ALL); what a second instance sends to the first.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Option<Page> {
        Self::ALL.get(i).copied()
    }
}

/// The command line: `dbb-settings [--page <name>] [--monitor secondary] [--scroll-to <points>] [--open-dropdown <key>]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub page: Option<Page>,
    /// `--monitor secondary`: open on the second monitor (a dev switch).
    pub secondary_monitor: bool,
    /// `--scroll-to <points>`: scroll the page this far down and keep the scroll bar shown (a dev switch for captures).
    pub scroll_to: Option<u32>,
    /// `--open-dropdown <row key>`: open that row's dropdown at start (a dev switch for captures).
    pub open_dropdown: Option<String>,
}

/// Parses the arguments after the program name. `--page general` and `--page=general` both work; anything else is an
/// error message for the user.
pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let monitor = if a == "--monitor" {
            Some(
                it.next()
                    .map(String::as_str)
                    .ok_or("--monitor needs a value (secondary)")?,
            )
        } else {
            a.strip_prefix("--monitor=")
        };
        if let Some(m) = monitor {
            if m != "secondary" {
                return Err(format!(
                    "unknown monitor: {m} (only \"secondary\" is known)"
                ));
            }
            out.secondary_monitor = true;
            continue;
        }
        let scroll = if a == "--scroll-to" {
            Some(
                it.next()
                    .map(String::as_str)
                    .ok_or("--scroll-to needs a number of points")?,
            )
        } else {
            a.strip_prefix("--scroll-to=")
        };
        if let Some(v) = scroll {
            out.scroll_to =
                Some(v.parse().map_err(|_| {
                    format!("--scroll-to needs a whole number of points, not \"{v}\"")
                })?);
            continue;
        }
        let dropdown = if a == "--open-dropdown" {
            Some(
                it.next()
                    .map(String::as_str)
                    .ok_or("--open-dropdown needs a row key (for example dock.hover_effect)")?,
            )
        } else {
            a.strip_prefix("--open-dropdown=")
        };
        if let Some(k) = dropdown {
            out.open_dropdown = Some(k.to_string());
            continue;
        }
        let value = if a == "--page" {
            it.next()
                .map(String::as_str)
                .ok_or("--page needs a page name")?
        } else if let Some(v) = a.strip_prefix("--page=") {
            v
        } else {
            return Err(format!("unknown argument: {a}"));
        };
        out.page = Some(Page::from_arg(value).ok_or_else(|| format!("unknown page: {value}"))?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
