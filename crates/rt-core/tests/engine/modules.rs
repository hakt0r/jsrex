use std::time::Duration;

use rt_core::{Runtime, RuntimeOptions};

use super::support::{
    free_port, http_get, https_identity, js_string, repo_root, unique_dir, wait_for_port, BOUND,
};

/// A `importmap.json` at the runtime root maps a bare specifier for modules in
/// subdirectories; targets are anchored to the map, not the importer.
#[cfg(unix)]
#[test]
fn root_import_map_resolves_bare_specifiers() {
    let repo = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-importmap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::os::unix::fs::symlink(repo.join("js"), dir.join("js")).unwrap();
    std::os::unix::fs::symlink(repo.join("vendor"), dir.join("vendor")).unwrap();
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    std::fs::write(
        dir.join("importmap.json"),
        r#"{"imports":{"answer":"./lib/answer.js"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("lib/answer.js"), "export const answer = 42;\n").unwrap();
    std::fs::write(
        dir.join("app/page.js"),
        "import { answer } from 'answer';\nexport const value = answer;\n",
    )
    .unwrap();
    let entry = dir.join("app/main.js");
    std::fs::write(
        &entry,
        "import { value } from './page.js';\nif (value !== 42) throw new Error('bad import map value');\n",
    )
    .unwrap();

    let mut rt = Runtime::try_new(&dir).expect("runtime loads the root import map");
    rt.run(entry.to_str().unwrap())
        .expect("bare specifier resolves");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A main module imports a JS module over `https://`; the loader follows a
/// redirect, resolves a relative import against the remote URL, and the imported
/// value flows back to a plaintext server the test observes.
#[test]
fn https_module_import_executes() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-modules");
    std::fs::create_dir_all(&dir).unwrap();
    let (cert_pem, key_pem) = https_identity();
    let module_port = free_port();
    let client_port = free_port();

    let server_entry = dir.join("modules_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

const modules = {{
  "/lib/real.js": "import {{ value }} from './dep.js';\nexport const answer = value + 1;\n",
  "/lib/dep.js": "export const value = 41;\n",
}};

const handler = (req) => {{
  if (req.url === "/redirect.js") return Response.redirect("/lib/real.js");
  const body = modules[req.url];
  if (body === undefined) return new Response("missing", {{ status: 404 }});
  return new Response(body, {{ headers: {{ "content-type": "text/javascript" }} }});
}};

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  handler,
);
"#,
        port = module_port,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });
    wait_for_port(module_port, Duration::from_secs(5));

    let client_entry = dir.join("modules_client.mjs");
    let client_src = format!(
        r#"
import {{ serve, Response }} from "rt:std";
import {{ answer }} from "https://127.0.0.1:{module_port}/redirect.js";

let handled = 0;
let handledAt = 0;
serve(
  {{ host: "127.0.0.1", port: {client_port} }},
  () => {{
    handled++;
    handledAt = Date.now();
    return new Response("answer=" + answer);
  }},
);

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
console.log("engine-modules: ok");
"#,
        module_port = module_port,
        client_port = client_port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let client = std::thread::spawn(move || http_get(client_port, "/"));
    let mut rt = Runtime::with_options(RuntimeOptions::new(&root).ca_cert(cert_pem.clone()))
        .expect("runtime builds");
    rt.run(client_entry.to_str().unwrap())
        .expect("module-import client runs");
    let (_head, body) = client.join().unwrap();

    assert_eq!(String::from_utf8_lossy(&body), "answer=42");
    let _ = server_thread;
}

/// A remote `.jsx` module is transformed by the loader exactly like a local one:
/// the fetched source holds raw JSX, the loader rewrites it against the
/// automatic runtime, and the imported component renders server-side. The plain
/// `.js` dependency it imports is passed through untouched.
#[test]
fn https_jsx_module_import_transforms_and_renders() {
    let root = repo_root();
    let (cert_pem, key_pem) = https_identity();
    let modules = r#"
  "/lib/App.jsx": "import { label } from './dep.js';\nexport function App({ name }) {\n  return <section id=\"app\"><h1 class=\"x\">{'hi ' + name}</h1><p>{label}</p></section>;\n}\n",
  "/lib/dep.js": "export const label = 'dep';\n",
"#;
    let (module_port, server_thread) = serve_https_modules("jsx", modules, &cert_pem, &key_pem);

    let dir = std::env::temp_dir().join("jsrex-engine-modules-jsx");
    std::fs::create_dir_all(&dir).unwrap();
    let client_port = free_port();
    let client_entry = dir.join("client.mjs");
    let client_src = format!(
        r#"
import {{ serve, Response }} from "rt:std";
import {{ h, render }} from "rt:ui";
import {{ App }} from "https://127.0.0.1:{module_port}/lib/App.jsx";

const body = render(h(App, {{ name: "world" }}));

let handled = 0;
let handledAt = 0;
serve(
  {{ host: "127.0.0.1", port: {client_port} }},
  () => {{
    handled++;
    handledAt = Date.now();
    return new Response(body, {{ headers: {{ "content-type": "text/html" }} }});
  }},
);

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
console.log("engine-modules-jsx: ok");
"#,
        module_port = module_port,
        client_port = client_port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let client = std::thread::spawn(move || http_get(client_port, "/"));
    let mut rt = Runtime::with_options(RuntimeOptions::new(&root).ca_cert(cert_pem.clone()))
        .expect("runtime builds");
    rt.run(client_entry.to_str().unwrap())
        .expect("remote JSX module runs");
    let (_head, body) = client.join().unwrap();

    assert!(
        String::from_utf8_lossy(&body)
            .contains(r#"<section id="app"><h1 class="x">hi world</h1><p>dep</p></section>"#),
        "remote JSX did not render:\n{}",
        String::from_utf8_lossy(&body)
    );
    let _ = server_thread;
}

/// A throw inside a remote `.jsx` module reports the ORIGINAL source line: the
/// loader attaches an inline source map to the transformed remote source just
/// as it does for a file, so the remote frame maps back before it is formatted.
#[test]
fn https_jsx_module_error_reports_original_line() {
    let root = repo_root();
    let (cert_pem, key_pem) = https_identity();
    let module = concat!(
        "export function Fuse() {\n",
        "  const el = <b>x</b>;\n",
        "  throw new Error(\"boom\");\n",
        "}\n",
    );
    let throw_line = module
        .lines()
        .position(|line| line.contains("boom"))
        .map(|index| index + 1)
        .unwrap();
    let modules = format!("\n  \"/lib/Boom.jsx\": {},\n", js_string(module));
    let (module_port, server_thread) =
        serve_https_modules("jsx-map", &modules, &cert_pem, &key_pem);

    let dir = std::env::temp_dir().join("jsrex-engine-modules-jsx-map");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("client.mjs");
    let source = format!(
        "import {{ Fuse }} from \"https://127.0.0.1:{module_port}/lib/Boom.jsx\";\n\
         try {{ Fuse(); }} catch (e) {{ throw new Error(e.stack); }}\n"
    );
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::with_options(RuntimeOptions::new(&root).ca_cert(cert_pem.clone()))
        .expect("runtime builds");
    let error = rt.run(entry.to_str().unwrap()).expect_err("module throws");
    let message = error.to_string();
    assert!(
        message.contains(&format!("Boom.jsx:{throw_line}")),
        "expected the original line {throw_line} in:\n{message}"
    );
    let _ = server_thread;
}

/// Boot an HTTPS server that serves each `modules` entry (a JS object-literal
/// body of `"path": "source"` pairs) as `text/javascript`; returns its port.
fn serve_https_modules(
    tag: &str,
    modules: &str,
    cert_pem: &str,
    key_pem: &str,
) -> (u16, std::thread::JoinHandle<()>) {
    let dir = std::env::temp_dir().join(format!("jsrex-engine-modules-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let entry = dir.join("server.mjs");
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:http";

const modules = {{{modules}}};

const handler = (req) => {{
  const body = modules[req.url];
  if (body === undefined) return new Response("missing", {{ status: 404 }});
  return new Response(body, {{ headers: {{ "content-type": "text/javascript" }} }});
}};

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  handler,
);
"#,
        modules = modules,
        port = port,
        cert = js_string(cert_pem),
        key = js_string(key_pem),
    );
    std::fs::write(&entry, source).unwrap();
    let root = repo_root();
    let thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        let _ = rt.run_auto(entry.to_str().unwrap());
    });
    wait_for_port(port, Duration::from_secs(5));
    (port, thread)
}

/// An in-memory entry runs without creating its module path on disk, and its
/// relative imports still resolve against that path's directory.
#[test]
fn in_memory_entry_runs_without_touching_the_disk() {
    let root = repo_root();
    let dir = unique_dir("memory-entry");
    std::fs::write(dir.join("dep.js"), "export const value = 41;\n").unwrap();
    let entry = dir.join(".jsrex-entry.mjs");
    let source =
        "import { value } from './dep.js';\nif (value !== 41) throw new Error('bad import');\n";

    let mut rt = Runtime::new(&root);
    rt.run_once_source(entry.to_str().unwrap(), source)
        .expect("in-memory entry runs");
    assert!(!entry.exists(), "the entry source must not touch the disk");
    let _ = std::fs::remove_dir_all(&dir);
}
