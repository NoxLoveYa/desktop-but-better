use super::*;

#[test]
fn each_engine_builds_its_url() {
    let cases = [
        (Engine::DuckDuckGo, "https://duckduckgo.com/?q=rust"),
        (Engine::Google, "https://www.google.com/search?q=rust"),
        (Engine::Bing, "https://www.bing.com/search?q=rust"),
        (Engine::Brave, "https://search.brave.com/search?q=rust"),
        (
            Engine::Startpage,
            "https://www.startpage.com/do/search?q=rust",
        ),
    ];
    for (engine, expected) in cases {
        assert_eq!(url(engine, "rust"), expected);
        assert!(is_search_url(expected));
    }
}

#[test]
fn text_is_percent_encoded_as_utf8() {
    assert_eq!(
        url(Engine::DuckDuckGo, "a b&c=d/\u{e9}"),
        "https://duckduckgo.com/?q=a%20b%26c%3Dd%2F%C3%A9"
    );
    assert_eq!(
        url(Engine::Bing, "A-z_0.9~"),
        "https://www.bing.com/search?q=A-z_0.9~"
    );
    assert_eq!(
        url(Engine::Google, "50%\n+"),
        "https://www.google.com/search?q=50%25%0A%2B"
    );
}

#[test]
fn long_text_is_cut_at_256_characters() {
    let text = "\u{e9}".repeat(300);
    let built = url(Engine::DuckDuckGo, &text);
    assert_eq!(built.matches("%C3%A9").count(), MAX_TEXT_CHARS);
}

#[test]
fn engine_names() {
    assert_eq!(name(Engine::DuckDuckGo), "DuckDuckGo");
    assert_eq!(name(Engine::Brave), "Brave Search");
}

#[test]
fn built_urls_are_search_urls() {
    for text in ["", "a b", "x&y=z", "\u{65e5}\u{672c}", "100%"] {
        assert!(is_search_url(&url(Engine::DuckDuckGo, text)), "{text:?}");
    }
}

#[test]
fn other_urls_are_refused() {
    for bad in [
        "http://duckduckgo.com/?q=x",
        "file:///C:/Windows/notepad.exe",
        "https://evil.example/?q=x",
        "https://duckduckgo.com.evil.example/?q=x",
        "https://evil.example/https://duckduckgo.com/?q=x",
        " https://duckduckgo.com/?q=x",
        "https://duckduckgo.com/?q=x&kl=us",
        "https://duckduckgo.com/?q=a b",
        "https://duckduckgo.com/?q=100%",
        "https://duckduckgo.com/?q=%zz",
        "https://duckduckgo.com/?q=x\n",
        "https://duckduckgo.com/",
        "",
    ] {
        assert!(!is_search_url(bad), "{bad:?}");
    }
}
