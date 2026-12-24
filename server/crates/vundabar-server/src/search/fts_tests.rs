//! Unit tests for the SQLite FTS5 fallback (`fts.rs`).

use super::*;

fn tokens(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|token| (*token).to_owned()).collect()
}

#[test]
fn fts_expression_quotes_every_token() {
    assert_eq!(fts_expression(&[]), None);
    assert_eq!(
        fts_expression(&tokens(&["Frieren", "elf"])).as_deref(),
        Some("\"Frieren\" AND \"elf\"")
    );
    // Embedded quotes are doubled; FTS operators inside quotes are literal.
    assert_eq!(
        fts_expression(&tokens(&["a\"b", "OR", "NEAR(x)"])).as_deref(),
        Some("\"a\"\"b\" AND \"OR\" AND \"NEAR(x)\"")
    );
}

#[test]
fn like_pattern_escapes_wildcards_and_escape_char() {
    assert_eq!(like_pattern("100%_a\\b"), "%100\\%\\_a\\\\b%");
    assert_eq!(like_pattern("Frieren"), "%Frieren%");
}

#[test]
fn fts_error_detection_matches_fts_and_syntax_messages() {
    assert!(looks_like_fts_error("fts5: syntax error near \"AND\""));
    assert!(looks_like_fts_error("no such table: main.watch_items_fts"));
    assert!(looks_like_fts_error("SQLITE_ERROR: syntax error"));
    assert!(!looks_like_fts_error("database is locked"));
    assert!(!looks_like_fts_error("no such column: nope"));
}

#[test]
fn like_score_ranks_fields() {
    let tokens = tokens(&["frieren"]);
    assert_eq!(like_score(&tokens, "Frieren", None), 1.0);
    assert_eq!(
        like_score(&tokens, "The Journey", Some("Frieren Chronicles")),
        0.8
    );
    assert_eq!(like_score(&tokens, "Beyond", None), 0.7);
}
