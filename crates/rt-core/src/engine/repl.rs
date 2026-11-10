//! The `jsrex` REPL: one persistent engine session, driven line by line.
//!
//! Each completed input is evaluated as a classic script in the global scope, so
//! `let`/`const`/`var` persist between lines the way a Node REPL's do. A line
//! that mentions top-level `await` is wrapped in an async IIFE and its promise
//! resolved against the event loop before the result is printed. The session is
//! bootstrapped exactly like a module run — the bootstrap script, `rt:global`,
//! then `rt:repl` — so `rt:std` and the Web globals are already in scope.

use std::io::{BufRead, IsTerminal, Write};

use deno_core::error::JsError;
use deno_core::v8;
use deno_core::PollEventLoopOptions;

use super::boot::{install_globals, BOOTSTRAP_JS};
use super::Runtime;
use crate::{resolve_specifier, Error};

const PRIMARY_PROMPT: &str = "> ";
const CONTINUATION_PROMPT: &str = "... ";

/// What an input is currently inside of, so bracket balancing ignores brackets
/// that live in strings and comments.
#[derive(Clone, Copy, PartialEq)]
enum Scan {
    Code,
    Single,
    Double,
    Template,
    LineComment,
    BlockComment,
}

impl Runtime {
    /// Run the line-oriented REPL over stdin/stdout until Ctrl-D or `.exit`.
    pub fn repl(&mut self) -> Result<(), Error> {
        self.bootstrap_repl()?;
        let show = self.repl_function("show")?;
        let interactive = std::io::stdin().is_terminal();
        let stdin = std::io::stdin();
        let mut input = stdin.lock().lines();
        let mut pending = String::new();
        while let Some(line) = next_line(interactive, !pending.is_empty(), &mut input)? {
            pending.push_str(&line);
            let (depth, uses_await) = scan(&pending);
            if depth > 0 || pending.trim_end().ends_with("=>") {
                pending.push('\n');
                continue;
            }
            let source = std::mem::take(&mut pending);
            let trimmed = source.trim();
            if trimmed == ".exit" {
                break;
            }
            if !trimmed.is_empty() {
                self.eval(&source, uses_await, &show)?;
            }
        }
        if interactive {
            println!();
        }
        Ok(())
    }

    /// Evaluate one completed input and print its completion value (or error).
    fn eval(
        &mut self,
        source: &str,
        uses_await: bool,
        show: &v8::Global<v8::Function>,
    ) -> Result<(), Error> {
        let Runtime { tokio, js, .. } = self;
        let value = if uses_await {
            match evaluate_await(js, source) {
                Ok(value) => value,
                Err(error) => return report(error),
            }
        } else {
            match js.execute_script("jsrex:repl", source.to_string()) {
                Ok(value) => value,
                Err(error) => return report(error),
            }
        };
        let value = if uses_await {
            let resolve = js.resolve(value);
            match tokio
                .block_on(js.with_event_loop_promise(resolve, PollEventLoopOptions::default()))
            {
                Ok(value) => value,
                Err(error) => return report(error),
            }
        } else {
            value
        };
        let call = js.call_with_args(show, &[value]);
        match tokio.block_on(js.with_event_loop_promise(call, PollEventLoopOptions::default())) {
            Ok(_) => Ok(()),
            Err(error) => report(error),
        }
    }

    /// Prepare the persistent session: the bootstrap script, the Web globals,
    /// then `rt:repl` (which publishes `rt:std` and `__repl.show`).
    fn bootstrap_repl(&mut self) -> Result<(), Error> {
        let Runtime {
            tokio,
            js,
            root,
            import_map,
            ..
        } = self;
        let url = resolve_specifier(root, import_map, "rt:repl", "")?;
        let specifier =
            deno_core::ModuleSpecifier::parse(&url).map_err(|e| Error::Engine(e.to_string()))?;
        tokio.block_on(async {
            js.execute_script("jsrex:internal/bootstrap", BOOTSTRAP_JS)
                .map_err(|e| Error::Engine(e.to_string()))?;
            install_globals(js, root, import_map).await?;
            let id = js
                .load_side_es_module(&specifier)
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;
            let evaluate = js.mod_evaluate(id);
            js.run_event_loop(PollEventLoopOptions::default())
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;
            evaluate.await.map_err(|e| Error::Engine(e.to_string()))?;
            Ok::<(), Error>(())
        })
    }

    /// The `globalThis.__repl.<member>` function installed by `rt:repl`.
    fn repl_function(&mut self, member: &str) -> Result<v8::Global<v8::Function>, Error> {
        let source = format!("globalThis.__repl.{member}");
        let value = self
            .js
            .execute_script("jsrex:repl", source)
            .map_err(|e| Error::Engine(e.to_string()))?;
        deno_core::scope!(scope, self.js);
        let local = v8::Local::new(scope, value);
        let function = v8::Local::<v8::Function>::try_from(local)
            .map_err(|_| Error::Engine("rt:repl did not install globalThis.__repl".to_string()))?;
        Ok(v8::Global::new(scope, function))
    }
}

/// Evaluate an input that uses top-level `await`. A single expression is
/// wrapped so its awaited value is returned (and printed); anything else — a
/// statement, a declaration — falls back to a plain async body. The probe runs
/// no side effects: an async body returns a promise, so a compile failure is the
/// only way `execute_script` errors here.
fn evaluate_await(
    js: &mut deno_core::JsRuntime,
    source: &str,
) -> Result<v8::Global<v8::Value>, Box<JsError>> {
    let expression = source.trim().trim_end_matches(';');
    let expression_form = format!("(async () => ({expression}))()");
    if let Ok(value) = js.execute_script("jsrex:repl", expression_form) {
        return Ok(value);
    }
    let body_form = format!("(async () => {{\n{source}\n}})()");
    js.execute_script("jsrex:repl", body_form)
}

fn next_line(
    interactive: bool,
    continuation: bool,
    input: &mut std::io::Lines<std::io::StdinLock<'_>>,
) -> Result<Option<String>, Error> {
    if interactive {
        let prompt = if continuation {
            CONTINUATION_PROMPT
        } else {
            PRIMARY_PROMPT
        };
        print!("{prompt}");
        std::io::stdout().flush().map_err(Error::Io)?;
    }
    match input.next() {
        Some(Ok(line)) => Ok(Some(line)),
        Some(Err(error)) => Err(Error::Io(error)),
        None => Ok(None),
    }
}

fn report(error: impl std::fmt::Display) -> Result<(), Error> {
    eprintln!("{error}");
    Ok(())
}

/// Bracket depth and whether `await` appears outside strings/comments. A depth
/// above zero (or a trailing `=>`) means the input is unfinished.
fn scan(source: &str) -> (i32, bool) {
    let mut depth = 0i32;
    let mut has_await = false;
    let mut word = String::new();
    let mut state = Scan::Code;
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if state == Scan::Code {
            if is_ident(c) {
                word.push(c);
                continue;
            }
            has_await |= word == "await";
            word.clear();
        }
        state = match (state, c) {
            (Scan::Code, '{' | '(' | '[') => {
                depth += 1;
                Scan::Code
            }
            (Scan::Code, '}' | ')' | ']') => {
                depth -= 1;
                Scan::Code
            }
            (Scan::Code, '\'') => Scan::Single,
            (Scan::Code, '"') => Scan::Double,
            (Scan::Code, '`') => Scan::Template,
            (Scan::Code, '/') if chars.peek() == Some(&'/') => {
                chars.next();
                Scan::LineComment
            }
            (Scan::Code, '/') if chars.peek() == Some(&'*') => {
                chars.next();
                Scan::BlockComment
            }
            (Scan::Single | Scan::Double | Scan::Template, '\\') => {
                chars.next();
                state
            }
            (Scan::Single, '\'') | (Scan::Double, '"') | (Scan::Template, '`') => Scan::Code,
            (Scan::LineComment, '\n') => Scan::Code,
            (Scan::BlockComment, '*') if chars.peek() == Some(&'/') => {
                chars.next();
                Scan::Code
            }
            (other, _) => other,
        };
    }
    has_await |= word == "await";
    (depth, has_await)
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}
