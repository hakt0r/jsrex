use std::fs;

use rt_core::Runtime;

use super::support::{js_string, repo_root};

#[test]
fn cli_vendors_and_removes_a_local_package() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-vendor-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("vendor.mjs");
    let run = root.join("js/rt/cli/vendor/run.js");

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";
import {{ readFile }} from "rt:io";

const files = {{
  "/pkg@1.2.3/index.js": "export*from'./lib/math.js'\n",
  "/pkg@1.2.3/lib/math.js": "import{{double as d}}from'/pkg@1.2.3/lib/double.js'\n" +
    "export const add=(v)=>d(v)\n",
  "/pkg@1.2.3/lib/double.js": "export const double = (value) => value * 2\n",
}};
const server = serve({{ host: "127.0.0.1", port: 0 }}, (request) => {{
  const body = files[request.url];
  return body === undefined ? new Response("missing", {{ status: 404 }}) : new Response(body);
}});

const dir = {dir};
const {{ add, remove }} = await import({run});
await add({{ spec: "http://127.0.0.1:" + server.port + "/pkg@1.2.3/index.js", alias: "demo", dir }});
server.close();

const map = JSON.parse(await readFile(dir + "/importmap.json", {{ encoding: "utf8" }}));
if (map.imports.demo !== "./vendor/http/pkg@1.2.3/entry.js") throw new Error("bad map: " + JSON.stringify(map));
const rewritten = await readFile(dir + "/vendor/http/pkg@1.2.3/entry.js", {{ encoding: "utf8" }});
if (!rewritten.includes("'./lib/math.js'")) throw new Error("entry not rewritten: " + rewritten);
const math = await readFile(dir + "/vendor/http/pkg@1.2.3/lib/math.js", {{ encoding: "utf8" }});
if (!math.includes("'./double.js'")) throw new Error("absolute import not rewritten: " + math);

await remove({{ spec: "demo", dir }});
const after = JSON.parse(await readFile(dir + "/importmap.json", {{ encoding: "utf8" }}));
if ("demo" in after.imports) throw new Error("remove left the map entry");
console.log("vendor: ok");
"#,
        dir = js_string(dir.to_str().unwrap()),
        run = js_string(run.to_str().unwrap()),
    );
    fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run_auto(entry.to_str().unwrap())
        .expect("vendor module should run cleanly");

    assert!(
        !dir.join("vendor/http").exists(),
        "remove should prune the package tree"
    );
    let _ = fs::remove_dir_all(&dir);
}
