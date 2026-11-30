//! The `.env` reader used by `crates/daemon/build.rs` for the OAuth client IDs (research R6).

#[path = "../build_env.rs"]
mod build_env;

use build_env::read_env;

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn reads_key_value_lines() {
    let text = "ASTRO_MS_CLIENT_ID=abc\nASTRO_GOOGLE_CLIENT_ID = def \n";
    assert_eq!(
        read_env(text),
        pairs(&[
            ("ASTRO_MS_CLIENT_ID", "abc"),
            ("ASTRO_GOOGLE_CLIENT_ID", "def")
        ])
    );
}

#[test]
fn skips_comments_and_blank_lines() {
    let text = "# client IDs\n\n   \nA=1\n  # B=2\n";
    assert_eq!(read_env(text), pairs(&[("A", "1")]));
}

#[test]
fn accepts_export_and_quotes() {
    let text = "export A=1\nB=\"two words\"\nC='x=y'\r\n";
    assert_eq!(
        read_env(text),
        pairs(&[("A", "1"), ("B", "two words"), ("C", "x=y")])
    );
}

#[test]
fn ignores_lines_without_a_key() {
    let text = "=nothing\njust text\nA=\n";
    assert_eq!(read_env(text), pairs(&[("A", "")]));
}
