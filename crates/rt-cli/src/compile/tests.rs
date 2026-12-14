use super::*;
use crate::registry::parse::parse as parse_args;

fn parsed(list: &[&str]) -> Result<Args, String> {
    let argv: Vec<String> = list.iter().map(|value| (*value).to_string()).collect();
    from_parsed(parse_args(&argv).map_err(|error| error.to_string())?)
}

#[test]
fn parses_entry_and_output() {
    let args =
        parsed(&["compile", "app.js", "--out", "app", "--root", "site"]).expect("parses");
    assert_eq!(args.entry, "app.js");
    assert_eq!(args.out.as_deref(), Some("app"));
    assert_eq!(args.root.as_deref(), Some("site"));
}

#[test]
fn requires_an_entry() {
    assert!(parsed(&["compile"]).is_err());
    assert!(parsed(&["compile", "app.js", "extra"]).is_err());
}

#[test]
fn finds_module_specifiers_in_source() {
    let text = "import { gpu } from 'rt:gpu'\nimport 'rt:http/server'\nconst x = 'rt:gpu'";
    assert_eq!(modules_in(text), vec!["rt:gpu", "rt:http/server"]);
}

fn allowlist_of(source: &str) -> String {
    let mut bundle = Bundle::new("app.js").expect("bundle");
    bundle.add_blob("app.js", source).expect("blob");
    embed_modules(&mut bundle).expect("allowlist");
    let mut found = String::new();
    for (path, bytes) in bundle.sources() {
        if path == rt_core::MODULE_ALLOWLIST {
            found = std::str::from_utf8(bytes).expect("utf8").to_string();
        }
    }
    found
}

#[test]
fn a_bundle_records_the_allowlist() {
    let text = allowlist_of("import 'rt:gpu'\nimport 'rt:std'");
    assert!(text.lines().any(|line| line == "rt:gpu"), "{text}");
    assert!(text.lines().any(|line| line == "rt:std"), "{text}");
}

#[test]
fn std_records_the_ffi_plugin_it_re_exports() {
    let text = allowlist_of("import { dlopen } from 'rt:std'");
    assert!(text.lines().any(|line| line == "rt:ffi"), "{text}");
}

#[test]
fn a_ui_subpath_records_the_native_module_it_needs() {
    let text = allowlist_of("import { Window } from 'rt:ui/gpui'");
    assert!(text.lines().any(|line| line == "rt:gpui"), "{text}");
    let text = allowlist_of("import { Window } from 'rt:ui/webview'");
    assert!(text.lines().any(|line| line == "rt:ui/webview"), "{text}");
}

#[test]
fn relative_and_comment_specifiers_are_told_apart() {
    let text = "// import 'rt:fake'\nexport * from './ffi.js'";
    assert_eq!(imports_in(text), vec!["./ffi.js"]);
}

#[test]
fn ignores_plain_text_without_a_specifier() {
    assert!(modules_in("the rt: prefix alone").is_empty());
    assert_eq!(modules_in("rt:audio.js"), vec!["rt:audio.js"]);
}
