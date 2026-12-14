//! Runtime-level test support: the mock registry, virtual modules and the
//! hoisting pass behind `mock.module`.
//!
//! ESM exports are immutable, so a mock cannot be installed after the graph has
//! been evaluated. The runner therefore does what Jest's transformer does — it
//! lifts `mock.module(...)` declarations out of the test file and evaluates them
//! in a generated prelude **before** the test module (and everything it imports)
//! is linked. The prelude runs each factory once and reports the resulting
//! export names through `op_test_mock_register`; from then on the loader serves
//! a proxy module for that URL, built from exactly those names.
//!
//! The registry lives in the runtime, never in the process: one test file cannot
//! observe another file's mocks even when the runner executes them in parallel.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Argument, Expression, Program};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

use crate::{ImportMap, ResolveError};

use super::test_size::TestSize;

/// Shared `URL -> exported names` table consulted by the module loader.
pub(crate) type MockMap = Rc<RefCell<HashMap<String, Vec<String>>>>;
/// Shared `URL -> source` table for generated modules (the mock prelude).
pub(crate) type VirtualMap = Rc<RefCell<HashMap<String, String>>>;

/// The prelude's module URL. It exists only in the virtual table.
pub(crate) const PRELUDE_URL: &str = "jsrex-test:prelude";
/// Query marker that makes the loader serve a mocked module's real source, so a
/// factory can implement partial mocks via `importOriginal()`.
pub(crate) const ORIGINAL_QUERY: &str = "jsrex_original=1";

/// The knobs the CLI passes into a test run.
#[derive(Clone, Debug)]
pub struct TestSettings {
    /// Stop after the first failing test.
    pub bail: bool,
    /// Per-test timeout in milliseconds; `None` lets the size budget decide.
    pub timeout_ms: Option<u64>,
    /// Rewrite snapshot files instead of comparing.
    pub update_snapshots: bool,
    /// Run only tests whose full name contains this string.
    pub filter: Option<String>,
    /// Run only tests at or below this size; heavier ones report as skipped.
    pub below: Option<TestSize>,
}

impl Default for TestSettings {
    fn default() -> Self {
        Self {
            bail: false,
            timeout_ms: None,
            update_snapshots: false,
            filter: None,
            below: None,
        }
    }
}

impl TestSettings {
    pub(crate) fn to_json(&self) -> String {
        serde_json::json!({
            "bail": self.bail,
            "timeout": self.timeout_ms,
            "update": self.update_snapshots,
            "filter": self.filter,
            "below": self.below.map(TestSize::as_str),
        })
        .to_string()
    }
}

/// Per-runtime test state: the shared registry handles plus the current file
/// and its finished report.
pub(crate) struct TestSupport {
    pub(crate) mocks: MockMap,
    pub(crate) virtuals: VirtualMap,
    pub(crate) root: PathBuf,
    pub(crate) import_map: ImportMap,
    pub(crate) file: Option<String>,
    pub(crate) report: Option<String>,
    pub(crate) settings: TestSettings,
}

impl TestSupport {
    pub(crate) fn new(root: PathBuf, import_map: ImportMap) -> Self {
        Self {
            mocks: Rc::new(RefCell::new(HashMap::new())),
            virtuals: Rc::new(RefCell::new(HashMap::new())),
            root,
            import_map,
            file: None,
            report: None,
            settings: TestSettings::default(),
        }
    }

    pub(crate) fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, ResolveError> {
        crate::resolve_specifier(&self.root, &self.import_map, specifier, referrer)
    }

    /// Drop every mock and virtual module between runs on a reused runtime.
    pub(crate) fn reset(&mut self) {
        self.mocks.borrow_mut().clear();
        self.virtuals.borrow_mut().clear();
        self.file = None;
        self.report = None;
        self.settings = TestSettings::default();
    }
}

/// Build the prelude module for `source`: `mock.module(...)` calls lifted to the
/// top, followed by `mock.__finalize()` so every factory has run before the
/// test's import graph is linked.
pub(crate) fn prelude(
    entry: &str,
    source: &str,
    settings: &TestSettings,
) -> Result<String, String> {
    let calls = mock_calls(source)?;
    let entry_json = serde_json::to_string(entry).map_err(|error| error.to_string())?;
    let settings_json = settings.to_json();
    let mut out = String::new();
    out.push_str("import { mock, fn, spyOn, expect, __begin } from 'test:runner';\n");
    out.push_str(&format!("__begin({entry_json}, {settings_json});\n"));
    out.push_str(&format!("mock.__setBase({entry_json});\n"));
    for call in &calls {
        let specifier =
            serde_json::to_string(&call.specifier).map_err(|error| error.to_string())?;
        out.push_str(&format!("mock.module({specifier}, {});\n", call.factory));
    }
    out.push_str("await mock.__finalize();\n");
    out.push_str("export {};\n");
    Ok(out)
}

/// Generate the source of a mocked module's proxy. Names come from the factory
/// result, so a mock exposes exactly what it returns — importing a name the
/// factory did not provide is a link error, with the name in the message.
pub(crate) fn proxy_source(url: &str, names: &[String]) -> String {
    if names.is_empty() {
        return "export {};\n".to_string();
    }
    let url_json = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".to_string());
    let mut out = format!(
        "import {{ mock as __mock }} from 'test:runner';\nconst __ns = __mock.__namespace({url_json});\n"
    );
    for (index, name) in names.iter().enumerate() {
        let literal = serde_json::to_string(name).unwrap_or_else(|_| "\"\"".to_string());
        out.push_str(&format!("const __v{index} = __ns[{literal}];\n"));
    }
    for (index, name) in names.iter().enumerate() {
        if name == "default" {
            out.push_str(&format!("export default __v{index};\n"));
        } else if is_identifier(name) {
            out.push_str(&format!("export {{ __v{index} as {name} }};\n"));
        } else {
            let literal = serde_json::to_string(name).unwrap_or_else(|_| "\"\"".to_string());
            out.push_str(&format!("export {{ __v{index} as {literal} }};\n"));
        }
    }
    out
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first == '$' || first.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c == '$' || c.is_ascii_alphanumeric())
}

struct MockCall {
    specifier: String,
    factory: String,
}

struct MockVisitor {
    calls: Vec<Candidate>,
}

struct Candidate {
    start: u32,
    specifier: String,
    factory_start: u32,
    factory_end: u32,
}

impl<'a> Visit<'a> for MockVisitor {
    fn visit_call_expression(&mut self, it: &oxc_ast::ast::CallExpression<'a>) {
        if let Some(candidate) = self.candidate(it) {
            self.calls.push(candidate);
        }
        oxc_ast_visit::walk::walk_call_expression(self, it);
    }
}

impl MockVisitor {
    fn candidate(&self, it: &oxc_ast::ast::CallExpression<'_>) -> Option<Candidate> {
        let Expression::StaticMemberExpression(member) = &it.callee else {
            return None;
        };
        if member.property.name != "module" {
            return None;
        }
        let Expression::Identifier(object) = &member.object else {
            return None;
        };
        if object.name != "mock" {
            return None;
        }
        let Some(Argument::StringLiteral(literal)) = it.arguments.first() else {
            return None;
        };
        let Some(factory) = it.arguments.get(1) else {
            return None;
        };
        let span = factory.span();
        Some(Candidate {
            start: it.span.start,
            specifier: literal.value.as_str()?.to_string(),
            factory_start: span.start,
            factory_end: span.end,
        })
    }
}

fn mock_calls(source: &str) -> Result<Vec<MockCall>, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::jsx()).parse();
    if parsed.fatal_error || !parsed.diagnostics.is_empty() {
        let message = parsed
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("test file does not parse: {message}"));
    }
    let program: &Program<'_> = &parsed.program;
    let mut visitor = MockVisitor { calls: Vec::new() };
    visitor.visit_program(program);
    visitor.calls.sort_by_key(|call| call.start);
    let mut kept: Vec<Candidate> = Vec::new();
    for candidate in visitor.calls {
        let nested = kept.iter().any(|outer| {
            candidate.start >= outer.factory_start && candidate.start < outer.factory_end
        });
        if !nested {
            kept.push(candidate);
        }
    }
    kept.into_iter()
        .map(|candidate| {
            let factory = source
                .get(candidate.factory_start as usize..candidate.factory_end as usize)
                .ok_or_else(|| "internal error: mock factory span out of range".to_string())?;
            Ok(MockCall {
                specifier: candidate.specifier,
                factory: factory.to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifts_simple_mock_calls() {
        let source = r#"
import { mock, fn } from 'test:runner';
mock.module('./api.js', () => ({ getUser: fn() }));
test('x', () => {});
"#;
        let prelude = prelude("file:///t.js", source, &TestSettings::default()).unwrap();
        assert!(prelude.contains("mock.module(\"./api.js\", () => ({ getUser: fn() }));"));
        assert!(prelude.contains("await mock.__finalize();"));
    }

    #[test]
    fn ignores_dynamic_specifiers() {
        let source = "mock.module(name, () => ({}));";
        let prelude = prelude("file:///t.js", source, &TestSettings::default()).unwrap();
        assert!(!prelude.contains("mock.module(name"));
    }

    #[test]
    fn nested_calls_inside_a_factory_are_not_hoisted_again() {
        let source =
            "mock.module('./a.js', () => { mock.module('./b.js', () => ({})); return {} });";
        let prelude = prelude("file:///t.js", source, &TestSettings::default()).unwrap();
        assert!(prelude.contains("mock.module(\"./a.js\""));
        assert!(!prelude.contains("mock.module(\"./b.js\""));
    }

    #[test]
    fn proxy_exposes_exact_factory_names() {
        let source = proxy_source("file:///api.js", &["default".into(), "fetchUser".into()]);
        assert!(source.contains("export default __v0;"));
        assert!(source.contains("export { __v1 as fetchUser };"));
    }
}
