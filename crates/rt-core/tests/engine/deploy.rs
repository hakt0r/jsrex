use rt_core::Runtime;

use super::support::repo_root;

/// `serve` + `fetch` in one runtime: the loop's tick drains the reactor and a
/// client `fetch` is a waiter, not a second drainer.
#[test]
fn fetch_and_serve_share_one_runtime() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-fetch-serve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("both.mjs");

    let source = r#"
import { serve, Response } from "rt:std";
const listener = serve({ host: "127.0.0.1", port: 0 }, () => new Response("local"));
const response = await fetch("http://127.0.0.1:" + listener.port + "/");
if ((await response.text()) !== "local") throw new Error("self fetch failed");
listener.close();
console.log("fetch-and-serve: ok");
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run_auto(entry.to_str().unwrap())
        .expect("fetch and serve should coexist");
    let _ = std::fs::remove_dir_all(&dir);
}
