use super::*;

#[test]
fn finds_all_static_forms() {
    let source = r#"
import { a } from './a.js'
import './side-effect.js'
import * as ns from "../ns.mjs"
export { b } from './b.js'
export * from './c.js'
const lazy = () => import('./lazy.js')
"#;
    assert_eq!(
        scan_imports(source),
        vec![
            "./a.js",
            "./side-effect.js",
            "../ns.mjs",
            "./b.js",
            "./c.js",
            "./lazy.js",
        ]
    );
}

#[test]
fn ignores_comments_strings_regexes_and_import_meta() {
    let source = r#"
// import './line-comment.js'
/* import './block-comment.js' */
const text = "import './string.js'"
const other = `import './template.js'`
const pattern = /import '.\/regex.js'/
const meta = import.meta.url
"#;
    assert!(scan_imports(source).is_empty());
}

#[test]
fn probes_extensions_alongside_the_importer() {
    assert_eq!(
        resolve_candidates("src/main.js", "./util"),
        vec!["src/util.js", "src/util.mjs", "src/util.jsx", "src/util"]
    );
    assert_eq!(
        resolve_candidates("src/main.js", "./data.json"),
        vec!["src/data.json"]
    );
    assert_eq!(
        resolve_candidates("src/main.js", "../shared/x.mjs"),
        vec!["shared/x.mjs"]
    );
}

fn table<'a>(pairs: &'a [(&'a str, &'a str)]) -> HashMap<&'a str, &'a [u8]> {
    pairs
        .iter()
        .map(|(path, source)| (*path, source.as_bytes()))
        .collect()
}

#[test]
fn reachable_follows_static_edges() {
    let files = table(&[
        ("src/main.js", "import './util'\nimport 'rt:std'"),
        ("src/util.js", "export * from './deep.mjs'"),
        ("src/deep.mjs", "export const deep = 1"),
        ("src/unused.js", "export const unused = 1"),
        ("assets/logo.png", "not a module"),
    ]);
    let keep = reachable(&files, "src/main.js");
    assert_eq!(keep.len(), 3);
    assert!(keep.contains("src/main.js"));
    assert!(keep.contains("src/util.js"));
    assert!(keep.contains("src/deep.mjs"));
    assert!(!keep.contains("src/unused.js"));
}

#[test]
fn reachable_follows_dynamic_imports_and_keeps_the_entry() {
    let files = table(&[
        ("main.js", "import('./lazy.js')"),
        ("lazy.js", ""),
        ("other.js", ""),
    ]);
    let keep = reachable(&files, "main.js");
    assert_eq!(keep.len(), 2);
    assert!(keep.contains("main.js"));
    assert!(keep.contains("lazy.js"));
}

#[test]
fn ignores_non_file_specifiers_and_root_escapes() {
    assert!(resolve_candidates("main.js", "rt:std").is_empty());
    assert!(resolve_candidates("main.js", "https://example.com/x.js").is_empty());
    assert!(resolve_candidates("main.js", "data:text/javascript,1").is_empty());
    assert!(resolve_candidates("main.js", "lodash").is_empty());
    assert!(resolve_candidates("main.js", "pkg/x.js").is_empty());
    assert!(resolve_candidates("src/main.js", "../../../escape.js").is_empty());
}
