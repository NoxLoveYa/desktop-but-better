//! The web search URL of the `?` mode, built locally (`docs/launcher-extras.md` §3.4). dbb makes no request itself.

use crate::catalog::Engine;

/// The most characters of the query that go into the URL (the field's limit).
pub const MAX_TEXT_CHARS: usize = 256;

/// The engine's display name.
pub const fn name(engine: Engine) -> &'static str {
    match engine {
        Engine::DuckDuckGo => "DuckDuckGo",
        Engine::Google => "Google",
        Engine::Bing => "Bing",
        Engine::Brave => "Brave Search",
        Engine::Startpage => "Startpage",
    }
}

/// The engine's search URL up to and including `q=`.
pub const fn template(engine: Engine) -> &'static str {
    match engine {
        Engine::DuckDuckGo => "https://duckduckgo.com/?q=",
        Engine::Google => "https://www.google.com/search?q=",
        Engine::Bing => "https://www.bing.com/search?q=",
        Engine::Brave => "https://search.brave.com/search?q=",
        Engine::Startpage => "https://www.startpage.com/do/search?q=",
    }
}

const ENGINES: [Engine; 5] = [
    Engine::DuckDuckGo,
    Engine::Google,
    Engine::Bing,
    Engine::Brave,
    Engine::Startpage,
];

fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// The search URL: the template plus `text` (cut at 256 characters) percent-encoded as UTF-8; every byte outside
/// `A-Z a-z 0-9 - . _ ~` is encoded, a space as `%20`.
pub fn url(engine: Engine, text: &str) -> String {
    let template = template(engine);
    let mut out = String::with_capacity(template.len() + text.len() * 3);
    out.push_str(template);
    for ch in text.chars().take(MAX_TEXT_CHARS) {
        let mut buf = [0u8; 4];
        for &b in ch.encode_utf8(&mut buf).as_bytes() {
            if is_unreserved(b) {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Whether the rest of a URL after the template is only unreserved characters and `%XX` escapes.
fn is_encoded(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b if is_unreserved(b) => i += 1,
            b'%' if bytes
                .get(i + 1..i + 3)
                .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) =>
            {
                i += 3;
            }
            _ => return false,
        }
    }
    true
}

/// Whether `candidate` is exactly what `url` builds for some engine and some text: the shell opens nothing else.
pub fn is_search_url(candidate: &str) -> bool {
    ENGINES.iter().any(|engine| {
        candidate
            .strip_prefix(template(*engine))
            .is_some_and(is_encoded)
    })
}

#[cfg(test)]
mod tests;
