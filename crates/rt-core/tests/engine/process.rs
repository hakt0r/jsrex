//! End-to-end tests for the `rt:process` child surface (Track F).
//!
//! Each test writes a module that drives `Command`/`ChildProcess` and runs it
//! through the real engine, so the ring reads, the `pidfd` exit wait and the
//! `stdin` backpressure are all exercised against real `/bin/...` binaries.

use rt_core::Runtime;

use super::support::repo_root;

/// Run `source` as an engine entry module; a thrown JS error fails the test.
fn run_js(tag: &str, source: &str) {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-process-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("entry.mjs");
    std::fs::write(&entry, source).unwrap();
    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .unwrap_or_else(|e| panic!("engine-process {tag} failed: {e}"));
}

/// `/bin/echo` output, decoded to text, with `code`/`success`.
#[test]
fn echo_output_decodes_to_text() {
    run_js(
        "echo",
        r#"
import { Command } from "rt:std";

const out = await new Command("/bin/echo", {
  args: ["hello"],
  stdout: { encoding: "utf8" },
}).output();
if (out.code !== 0 || out.success !== true) throw new Error("code=" + out.code);
if (out.stdout !== "hello\n") throw new Error("stdout=" + JSON.stringify(out.stdout));
if (out.stderr.length !== 0) throw new Error("stderr=" + JSON.stringify(out.stderr));
console.log("echo ok");
"#,
    );
}

/// `cat` with piped stdin → stdout, read line by line.
#[test]
fn cat_stdin_to_stdout_line_reading() {
    run_js(
        "lines",
        r#"
import { Command } from "rt:std";

const child = new Command("/bin/cat", { stdin: "piped", stdout: { encoding: "utf8" } }).spawn();
child.stdin.write("one\ntwo\nthree\n");
child.stdin.end();

const lines = [];
for await (const line of child.stdout.lines()) lines.push(line);
if (lines.join(",") !== "one,two,three") throw new Error("lines=" + lines.join(","));

const status = await child.status;
if (!status.success) throw new Error("status=" + JSON.stringify(status));
console.log("lines ok");
"#,
    );
}

/// `text()` collects every chunk; ordered, backpressured stdin writes.
#[test]
fn text_collects_all_chunks() {
    run_js(
        "text",
        r#"
import { Command } from "rt:std";

const child = new Command("/bin/cat", { stdin: "piped" }).spawn();
await child.stdin.write("alpha");
await child.stdin.write("beta");
await child.stdin.end();

const text = await child.stdout.text();
if (text !== "alphabeta") throw new Error("text=" + JSON.stringify(text));
console.log("text ok");
"#,
    );
}

/// Exit code and `success` for both a failing and a clean command.
#[test]
fn exit_code_and_success() {
    run_js(
        "exit",
        r#"
import { Command } from "rt:std";

const failed = await new Command("/bin/sh", { args: ["-c", "exit 3"] }).status();
if (failed.code !== 3 || failed.success !== false) throw new Error("code=" + failed.code);

const clean = await new Command("/bin/sh", { args: ["-c", "exit 0"] }).output();
if (!clean.success || clean.code !== 0) throw new Error("not success");
console.log("exit ok");
"#,
    );
}

/// A killed process reports the terminating signal, not an exit code.
#[test]
fn killed_process_reports_signal() {
    run_js(
        "kill",
        r#"
import { Command } from "rt:std";

const child = new Command("/bin/sleep", { args: ["30"] }).spawn();
child.kill("SIGKILL");
const status = await child.status;
if (status.signal !== "SIGKILL") throw new Error("signal=" + status.signal);
if (status.code !== null) throw new Error("code=" + status.code);
console.log("kill ok");
"#,
    );
}

/// An `AbortSignal` passed to `spawn()` kills the child on abort.
#[test]
fn abort_signal_kills_the_child() {
    run_js(
        "abort",
        r#"
import { Command } from "rt:std";

const controller = new AbortController();
const child = new Command("/bin/sleep", { args: ["30"], signal: controller.signal }).spawn();
controller.abort();
const status = await child.status;
if (status.signal !== "SIGTERM") throw new Error("signal=" + status.signal);
console.log("abort ok");
"#,
    );
}

/// One command's stdout piped into another's stdin, shell-style.
#[test]
fn pipe_one_command_into_another() {
    run_js(
        "pipe",
        r#"
import { Command } from "rt:std";

const producer = new Command("/bin/echo", { args: ["piped-through"] }).spawn();
const consumer = new Command("/bin/cat", { stdin: "piped", stdout: { encoding: "utf8" } }).spawn();

await producer.stdout.pipeTo(consumer.stdin);
const text = await consumer.stdout.text();
if (text !== "piped-through\n") throw new Error("text=" + JSON.stringify(text));
console.log("pipe ok");
"#,
    );
}

/// Without an encoding, `stdout` is raw `Uint8Array` bytes.
#[test]
fn stdout_defaults_to_bytes() {
    run_js(
        "bytes",
        r#"
import { Command } from "rt:std";

const out = await new Command("/bin/echo", { args: ["bytes"] }).output();
if (!(out.stdout instanceof Uint8Array)) throw new Error("not bytes: " + Object.prototype.toString.call(out.stdout));
if (out.stdout.length === 0) throw new Error("empty stdout");
console.log("bytes ok");
"#,
    );
}

/// A running event loop (`__jsrexTick`, as a shell/REPL drives it) must not
/// steal a child's pipe completions: reads still land while the loop ticks.
#[test]
fn reads_survive_a_running_tick_loop() {
    run_js(
        "tickloop",
        r#"
import { Command } from "rt:std";

const child = new Command("/bin/sh", { args: ["-c", "seq 1 20000"], stdout: { encoding: "utf8" }, bufSize: 4096 }).spawn();

let ticking = true;
const ticker = (async () => {
  while (ticking) {
    globalThis.__jsrexTick();
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
})();

const text = await child.stdout.text();
ticking = false;
await ticker;

const lines = text.trim().split("\n");
if (lines.length !== 20000) throw new Error("lines=" + lines.length);
if (lines[0] !== "1" || lines[19999] !== "20000") throw new Error("edges=" + lines[0] + "," + lines[19999]);
console.log("tickloop ok");
"#,
    );
}

/// Stdout chunks are zero-copy views over the read arena: the view's buffer is
/// the arena's cached `ArrayBuffer`, and releasing it does not corrupt the next
/// read (which reuses the slot).
#[test]
fn stdout_chunks_alias_the_read_arena() {
    run_js(
        "zero-copy",
        r#"
import { Command } from "rt:std";

const child = new Command("/bin/sh", {
  args: ["-c", "printf first; sleep 0.2; printf second"],
  bufSize: 4096,
}).spawn();

const chunks = [];
for await (const chunk of child.stdout) {
  if (!(chunk instanceof Uint8Array)) throw new Error("not a Uint8Array");
  if (chunk.buffer !== globalThis.core.arena(chunk.arena)) throw new Error("chunk does not alias the arena");
  chunks.push(new TextDecoder().decode(chunk));
  chunk.release();
}

if (chunks.length < 2) throw new Error("expected two reads, got " + chunks.length);
if (chunks.join("") !== "firstsecond") throw new Error("payload=" + JSON.stringify(chunks.join("")));
const status = await child.status;
if (!status.success) throw new Error("status=" + JSON.stringify(status));
console.log("zero-copy ok");
"#,
    );
}

/// `env`/`clearEnv` and `cwd` reach the child.
#[test]
fn env_and_cwd_are_applied() {
    run_js(
        "env",
        r#"
import { Command } from "rt:std";

const env = await new Command("/bin/sh", {
  args: ["-c", 'printf "%s" "$FOO"'],
  env: { FOO: "bar" },
  clearEnv: true,
  stdout: { encoding: "utf8" },
}).output();
if (env.stdout !== "bar") throw new Error("env=" + JSON.stringify(env.stdout));

const pwd = await new Command("/bin/sh", {
  args: ["-c", "pwd"],
  cwd: "/tmp",
  stdout: { encoding: "utf8" },
}).output();
if (pwd.stdout.trim() !== "/tmp") throw new Error("cwd=" + JSON.stringify(pwd.stdout));
console.log("env/cwd ok");
"#,
    );
}

/// `Command({ fds })` maps inherited descriptors onto child fds 3..N.
#[test]
fn command_maps_inherited_fds_from_three() {
    use std::os::unix::io::AsRawFd;
    let dir = std::env::temp_dir().join("jsrex-engine-process-fds");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mapped.txt");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    let raw = file.as_raw_fd();
    let source = format!(
        r#"
import {{ Command }} from "rt:std";

const status = await new Command("/bin/sh", {{
  args: ["-c", "printf mapped >&3"],
  stdin: "null",
  stdout: "null",
  stderr: "null",
  fds: [{raw}],
}}).status();
if (!status.success) throw new Error("status=" + JSON.stringify(status));
console.log("fds ok");
"#
    );
    run_js("fds", &source);
    drop(file);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mapped");
}
