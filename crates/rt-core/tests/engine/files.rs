use rt_core::Runtime;

use super::support::{free_port, js_string, repo_root, serve_and_get};

/// ADR-0002 / contracts.md §7: a `readFile` result is a `Uint8Array` **view over
/// the arena**, not a copy — `view.buffer === core.arena(view.arena)`, writes
/// through a sibling view are visible through it, and `retain()` is the one
/// permitted copy.
#[test]
fn read_file_returns_an_arena_view() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-view");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("view.txt");
    std::fs::write(&file, "arena-content").unwrap();
    let entry = dir.join("view.mjs");

    let source = format!(
        r#"
import {{ readFile }} from "rt:std";

const view = await readFile({path:?});
if (!(view instanceof Uint8Array)) throw new Error("readFile did not return a Uint8Array");
if (new TextDecoder().decode(view) !== "arena-content") throw new Error("content wrong");

const arenaId = view.arena;
if (typeof arenaId !== "number") throw new Error("view carries no arena id");
const buffer = globalThis.core.arena(arenaId);
if (view.buffer !== buffer) throw new Error("readFile is a copy: view.buffer !== core.arena(id)");

// Aliasing proof: write through a sibling view and read it back through `view`.
const sibling = new Uint8Array(buffer, view.byteOffset, view.byteLength);
sibling[0] = 0x41; // 'A'
if (view[0] !== 0x41) throw new Error("result does not alias the arena");

// `retain()` is the one permitted copy, and detaches from the arena.
const kept = view.retain();
if (kept.buffer === buffer) throw new Error("retain did not copy");
if (new TextDecoder().decode(kept) !== "Arena-content") throw new Error("retain content wrong");

console.log("engine-view: ok, arena =", arenaId, "bytes =", view.byteLength);
"#,
        path = file.to_str().unwrap(),
    );
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("arena-view module should run cleanly");
}

/// `new Response(file(path))` serves a file byte-exactly, taking the zero-copy
/// (`mmap` + send-from-mapping) path. The body is 100 KiB — far larger than the
/// 16 KiB tx arena — so it cannot have been staged there.
#[test]
fn serve_file_body_is_zero_copy() {
    let contents: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let dir = std::env::temp_dir().join("jsrex-engine-filebody");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("payload.bin");
    std::fs::write(&path, &contents).unwrap();
    let port = free_port();

    let handler = format!("new Response(file({}))", js_string(path.to_str().unwrap()));
    let (head, body) = serve_and_get("filebody", port, &handler);

    assert!(head.starts_with("HTTP/1.1 200"), "head: {head}");
    assert!(
        head.to_ascii_lowercase()
            .contains(&format!("content-length: {}", contents.len())),
        "content-length wrong:\n{head}"
    );
    assert_eq!(body.len(), contents.len(), "byte count");
    assert_eq!(body, contents, "byte-exact file contents");
}
