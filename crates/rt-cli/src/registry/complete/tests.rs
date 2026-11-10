use super::{complete_line, lex};

fn values(line: &str) -> Vec<String> {
    complete_line(line, line.len())
        .items
        .into_iter()
        .map(|item| item.value)
        .collect()
}

#[test]
fn lexer_keeps_quoted_words_and_offsets() {
    let lexed = lex("jsrex cloud show 'app auth' ", 28);
    assert_eq!(lexed.tokens, ["jsrex", "cloud", "show", "app auth"]);
    assert_eq!(lexed.current, "");
    assert_eq!(lexed.start, 28);
}

#[test]
fn completes_commands_at_each_level() {
    let top = values("jsrex ");
    assert!(top.contains(&"run".to_string()));
    assert!(top.contains(&"deploy".to_string()));
    assert!(top.contains(&"rm".to_string()));
    assert!(!top.contains(&"-h".to_string()));
    assert!(!top.contains(&"--help".to_string()));

    let cloud = values("jsrex cloud ");
    assert!(cloud.contains(&"show".to_string()));
    assert!(cloud.contains(&"apply".to_string()));

    let deploy = values("jsrex deploy ");
    assert!(deploy.contains(&"keygen".to_string()));
    assert!(deploy.contains(&"token".to_string()));
}

#[test]
fn completes_flags_and_values() {
    let flags = values("jsrex cloud apply --");
    assert!(flags.contains(&"--dns".to_string()));
    assert!(flags.contains(&"--json".to_string()));

    let put = values("jsrex cloud put --f");
    assert!(put.contains(&"--file".to_string()));
    assert!(!put.contains(&"--force".to_string()));
}

#[test]
fn completion_spans_the_current_word() {
    let answer = complete_line("jsrex cloud put --f", 19);
    assert_eq!(answer.start, 16);
    assert_eq!(answer.end, 19);
}
