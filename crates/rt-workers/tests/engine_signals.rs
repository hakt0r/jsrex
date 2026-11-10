#![cfg(feature = "engine-core")]

use std::path::PathBuf;

use rt_core::Runtime;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn worker_messages_and_termination_reach_signals_without_a_flush() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-workers-engine-signals");
    std::fs::create_dir_all(&dir).unwrap();

    let child = dir.join("child.mjs");
    std::fs::write(
        &child,
        r#"
import { parentPort } from 'rt:workers'
const start = Date.now()
while (Date.now() - start < 3000 && parentPort.messages.value.length === 0) {
  globalThis.__jsrexTick()
  await new Promise((resolve) => setTimeout(resolve, 5))
}
const received = parentPort.messages.value
parentPort.postMessage(received.length > 0 ? received[0] : null)
"#,
    )
    .unwrap();

    let entry = dir.join("parent.mjs");
    let child_url = format!("{:?}", child.to_str().unwrap());
    let source = format!(
        r#"
import {{ Worker }} from 'rt:workers'
const worker = new Worker({child_url})
worker.postMessage('ping')
const start = Date.now()
while (Date.now() - start < 5000 && worker.messages.value.length === 0) {{
  globalThis.__jsrexTick()
  await new Promise((resolve) => setTimeout(resolve, 5))
}}
if (worker.messages.value.length !== 1) throw new Error('messages: ' + JSON.stringify(worker.messages.value))
if (worker.messages.value[0] !== 'ping') throw new Error('message = ' + JSON.stringify(worker.messages.value[0]))
while (Date.now() - start < 5000 && !worker.terminated) {{
  globalThis.__jsrexTick()
  await new Promise((resolve) => setTimeout(resolve, 5))
}}
if (!worker.terminated) throw new Error('worker never flipped to terminated')
console.log('worker-signals: ok')
"#
    );
    std::fs::write(&entry, source).unwrap();

    let extension = rt_workers::engine::extension(rt_workers::engine::WorkerInner::parent(&root));
    let mut runtime = Runtime::with_extensions(&root, vec![extension]).expect("runtime builds");
    runtime
        .run(entry.to_str().unwrap())
        .expect("worker signals module runs");
}
