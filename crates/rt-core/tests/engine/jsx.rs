use rt_core::Runtime;

use super::support::{free_port, http_get, repo_root, BOUND};

/// `.jsx` modules are transformed by the loader (automatic runtime: the
/// transformer imports `rt:ui/jsx-runtime`) and rendered server-side through
/// `rt:ui`; a component resolves both as `./App.jsx` and extensionless `./App`.
#[test]
fn jsx_modules_transform_and_render() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-jsx");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();

    let app = r#"
export function App({ name }) {
  return <section id="app"><h1 class="x">{"hi " + name}</h1><p>{"bye"}</p></section>;
}
export function Frag({ name }) {
  return <><span>inner</span>{name}</>;
}
export function Pair() {
  return <div class="pair"><b>one</b><i>two</i></div>;
}
export default App;
"#;
    std::fs::write(dir.join("App.jsx"), app).unwrap();

    let entry = dir.join("entry.jsx");
    let source = format!(
        r#"
import {{ render }} from "rt:ui";
import {{ serve, Response }} from "rt:std";
import App, {{ Frag, Pair }} from "./App.jsx";
import DefaultApp from "./App";
import LegacyApp from "./App.js";

const page = render(<App name="world" />);
const extensionless = render(<DefaultApp name="extless" />);
const legacy = render(<LegacyApp name="legacy" />);
const fragment = render(<Frag name="tail" />);
const pair = render(<Pair />);
const body = [page, extensionless, legacy, fragment, pair].join("|");

let handled = 0;
let handledAt = 0;
serve({{ host: "127.0.0.1", port: {port} }}, () => {{
  handled++;
  handledAt = Date.now();
  return new Response(body, {{ headers: {{ "content-type": "text/html" }} }});
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
console.log("engine-jsx: ok");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || http_get(port, "/"));
    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("jsx module runs cleanly");
    let (_head, body) = client.join().unwrap();
    let body = String::from_utf8_lossy(&body);

    assert!(
        body.contains(r#"<section id="app"><h1 class="x">hi world</h1><p>bye</p></section>"#),
        "nested markup missing:\n{body}"
    );
    assert!(
        body.contains(r#"<h1 class="x">hi extless</h1>"#),
        "extensionless import markup missing:\n{body}"
    );
    assert!(
        body.contains(r#"<h1 class="x">hi legacy</h1>"#),
        "`.js` fallback to `.jsx` markup missing:\n{body}"
    );
    assert!(
        body.contains("<span>inner</span>tail"),
        "fragment markup missing:\n{body}"
    );
    assert!(
        body.contains(r#"<div class="pair"><b>one</b><i>two</i></div>"#),
        "static sibling children (jsxs) markup missing:\n{body}"
    );
}

/// A throw inside a `.jsx` module reports the ORIGINAL source line: the loader
/// attaches an inline source map, so V8 maps the transformed frame back before
/// the stack is formatted. The injected jsx-runtime import shifts the output, so
/// the transformed line would differ from the original without the map.
#[test]
fn jsx_error_reports_original_line() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-jsx-map");
    std::fs::create_dir_all(&dir).unwrap();

    let module = concat!(
        "export function Boom() {\n",
        "  const el = <p>hi</p>;\n",
        "  return el;\n",
        "}\n",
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
    std::fs::write(dir.join("Boom.jsx"), module).unwrap();

    let entry = dir.join("entry.mjs");
    let source = "import { Fuse } from \"./Boom.jsx\";\ntry { Fuse(); } catch (e) { throw new Error(e.stack); }\n";
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    let error = rt.run(entry.to_str().unwrap()).expect_err("module throws");
    let message = error.to_string();
    assert!(
        message.contains(&format!("Boom.jsx:{throw_line}")),
        "expected the original line {throw_line} in:\n{message}"
    );
}

/// The `rt:jsx` op transforms source for callers outside the loader. The
/// default keeps the server runtime; an explicit import source lets an app
/// serve transformed `.jsx` to a browser with its own runtime.
#[test]
fn jsx_transform_op_uses_the_requested_runtime() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-jsx-op");
    std::fs::create_dir_all(&dir).unwrap();

    let entry = dir.join("entry.mjs");
    let source = r#"
import { transform } from "rt:jsx";
const server = await transform("const el = <div class=\"x\">hi</div>;");
if (!server.includes("rt:ui/jsx-runtime")) throw new Error(server);
const browser = await transform("const el = <div class=\"x\">hi</div>;", "inline.jsx", "/public");
if (!browser.includes("/public/jsx-runtime")) throw new Error(browser);
if (!browser.includes('_jsx("div"')) throw new Error(browser);
console.log("engine-jsx-op: ok");
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("rt:jsx transforms custom runtimes");
}

/// TypeScript syntax is rejected: the parser runs in JSX (not TSX) mode, so a
/// `.jsx` module with type annotations fails to load instead of being stripped.
#[test]
fn jsx_with_typescript_syntax_fails_to_load() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-jsx-ts");
    std::fs::create_dir_all(&dir).unwrap();

    std::fs::write(dir.join("bad.jsx"), "export const x: number = 1;\n").unwrap();
    let entry = dir.join("entry.mjs");
    std::fs::write(&entry, "import \"./bad.jsx\";\n").unwrap();

    let mut rt = Runtime::new(&root);
    let result = rt.run(entry.to_str().unwrap());
    assert!(result.is_err(), "TS syntax in a .jsx module must not load");
}
