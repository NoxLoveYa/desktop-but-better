use super::*;

fn link(name: &str, bytes: &[u8], modified: i64) -> RecentLink {
    RecentLink {
        file_name: name.into(),
        bytes: bytes.to_vec(),
        modified,
    }
}

/// A fake `.lnk` reader: the bytes are the target, `!` gives a link that does not parse, `-` a link without a target.
fn parse(bytes: &[u8]) -> Option<ParsedLink> {
    match bytes {
        b"!" => None,
        b"-" => Some(ParsedLink::default()),
        target => Some(ParsedLink {
            target: Some(String::from_utf8_lossy(target).into_owned()),
            ..ParsedLink::default()
        }),
    }
}

fn no_env(_: &str) -> Option<String> {
    None
}

#[test]
fn a_link_becomes_a_document_with_name_folder_and_type() {
    let links = [link("Report.pdf", br"C:\Users\a\Docs\Report.pdf", 77)];
    let docs = docs_from(&links, parse, &no_env);
    assert_eq!(
        docs,
        vec![Doc {
            path: r"C:\Users\a\Docs\Report.pdf".into(),
            name: "Report.pdf".into(),
            folder: r"C:\Users\a\Docs".into(),
            type_text: "PDF file".into(),
            modified: 77,
            is_folder: false,
        }]
    );
}

#[test]
fn links_that_do_not_parse_or_have_no_file_target_are_skipped() {
    let links = [
        link("bad", b"!", 5),
        link("shell item", b"-", 4),
        link("web", b"https://example.com/a.html", 3),
        link(
            "parsing name",
            b"::{26EE0668-A00A-44D7-9371-BEB064C98683}",
            2,
        ),
        link("ok", br"C:\a\ok.txt", 1),
    ];
    let docs = docs_from(&links, parse, &no_env);
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].name, "ok");
}

#[test]
fn the_same_target_is_listed_once_and_at_most_five_are_shown() {
    let mut links = vec![
        link("a", br"C:\x\a.txt", 9),
        link("a again", br"c:\X\A.TXT", 8),
    ];
    links.extend((0..10).map(|i| link(&format!("f{i}"), format!(r"C:\x\f{i}.txt").as_bytes(), i)));
    let docs = docs_from(&links, parse, &no_env);
    assert_eq!(docs.len(), SHOWN);
    assert_eq!(docs[0].name, "a");
    assert_eq!(docs[1].name, "f0");
}

#[test]
fn environment_variables_in_a_target_are_expanded() {
    let env = |name: &str| (name == "USERPROFILE").then(|| r"C:\Users\a".to_string());
    let docs = docs_from(&[link("n", br"%USERPROFILE%\notes.txt", 1)], parse, &env);
    assert_eq!(docs[0].path, r"C:\Users\a\notes.txt");
}

#[test]
fn a_target_without_an_extension_is_taken_for_a_folder() {
    let docs = docs_from(
        &[link("Projects", br"C:\Users\a\Projects", 1)],
        parse,
        &no_env,
    );
    assert!(docs[0].is_folder);
    assert_eq!(docs[0].type_text, "");
}

/// The real Recent folder through the real `.lnk` reader (read only; only counts are printed).
/// Run: `cargo test -p dbb-shell launcher::sources::recent -- --ignored --nocapture`.
#[test]
#[ignore = "reads the Recent folder"]
fn live_the_recent_folder_through_the_real_link_reader() {
    let started = std::time::Instant::now();
    let links = recent::read(READ);
    let docs = docs_from(&links, lnk::parse, &|name| std::env::var(name).ok());
    println!(
        "recent: {} link(s) read, {} document(s) shown, {} ms",
        links.len(),
        docs.len(),
        started.elapsed().as_millis()
    );
    assert!(docs.len() <= SHOWN);
    assert!(docs
        .iter()
        .all(|d| crate::launcher::path::is_file_path(&d.path)));
}
