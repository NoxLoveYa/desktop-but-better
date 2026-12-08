use super::{evaluate, text};

#[test]
fn length_limit_counts_characters() {
    let ok = format!("{}11", "1+".repeat(63));
    assert_eq!(ok.chars().count(), 128);
    assert_eq!(text(&ok).as_deref(), Some("74"));
    let long = format!("{}1", "1+".repeat(64));
    assert_eq!(long.chars().count(), 129);
    assert_eq!(text(&long), None);
    // 128 characters but 253 bytes: the limit is characters.
    let wide = format!("{}11", "1×".repeat(63));
    assert_eq!(wide.chars().count(), 128);
    assert_eq!(text(&wide).as_deref(), Some("11"));
}

#[test]
fn parenthesis_depth_32_passes_and_33_is_refused() {
    let nest = |n: usize| format!("{}1{}+1", "(".repeat(n), ")".repeat(n));
    assert_eq!(text(&nest(32)).as_deref(), Some("2"));
    assert_eq!(text(&nest(33)), None);
}

#[test]
fn prefix_sign_and_power_depth_count_too() {
    assert_eq!(
        text(&format!("{}1+1", "-".repeat(32))).as_deref(),
        Some("2")
    );
    assert_eq!(text(&format!("{}1+1", "-".repeat(33))), None);
    assert_eq!(text(&format!("1{}", "^1".repeat(32))).as_deref(), Some("1"));
    assert_eq!(text(&format!("1{}", "^1".repeat(33))), None);
}

#[test]
fn function_nesting_counts() {
    // 16 parentheses plus n calls: 32 levels pass, 33 do not (the query stays under 128 characters).
    let nest = |n: usize| {
        format!(
            "{}{}1{}{}+1",
            "(".repeat(16),
            "abs(".repeat(n),
            ")".repeat(n),
            ")".repeat(16)
        )
    };
    assert_eq!(text(&nest(16)).as_deref(), Some("2"));
    assert_eq!(text(&nest(17)), None);
}

#[test]
fn huge_input_is_refused_fast() {
    assert_eq!(evaluate(&"(".repeat(100_000), '.'), None);
    assert_eq!(evaluate(&"9".repeat(100_000), '.'), None);
}
