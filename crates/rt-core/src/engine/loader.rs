use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use deno_core::error::ModuleLoaderError;
use deno_core::{
    ModuleLoadOptions, ModuleLoadReferrer, ModuleLoadResponse, ModuleLoader, ModuleSource,
    ModuleSourceCode, ModuleSpecifier, ModuleType, ResolutionKind,
};
use oxc_allocator::Allocator;
use oxc_ast::ast::Program;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use oxc_transformer::{JsxOptions, JsxRuntime, TransformOptions, Transformer};

use rt_http::ClientConfig;
use rt_ring::Reactor;

use crate::{resolve_specifier, Assets, ImportMap};

use super::loader_net::{self, CachedRemote};
use super::test_support::{proxy_source, MockMap, VirtualMap, ORIGINAL_QUERY};

pub(crate) struct RtModuleLoader {
    pub(crate) root: PathBuf,
    pub(crate) import_map: ImportMap,
    /// Sources compiled into the binary; served before touching the disk.
    pub(crate) assets: Assets,
    /// The runtime's single reactor, attached right after `Runtime` builds it.
    pub(crate) reactor: Rc<RefCell<Option<Arc<Reactor>>>>,
    /// TLS config for `https://` imports — the same transport as `fetch`.
    pub(crate) client: ClientConfig,
    /// Remote source, keyed by requested URL; one fetch per URL per run.
    pub(crate) cache: Rc<RefCell<HashMap<String, CachedRemote>>>,
    /// Test mocks, keyed by resolved URL. Empty outside a test run.
    pub(crate) mocks: MockMap,
    /// Generated modules (the mock prelude), keyed by URL.
    pub(crate) virtuals: VirtualMap,
}

fn loader_error(msg: impl std::fmt::Display) -> ModuleLoaderError {
    ModuleLoaderError::generic(msg.to_string())
}

impl RtModuleLoader {
    fn load_remote(
        &self,
        identity: &ModuleSpecifier,
        fetch: &ModuleSpecifier,
    ) -> ModuleLoadResponse {
        let Some(reactor) = self.reactor.borrow().clone() else {
            return ModuleLoadResponse::Async(Box::pin(no_reactor()));
        };
        let client = self.client.clone();
        let cache = Rc::clone(&self.cache);
        ModuleLoadResponse::Async(Box::pin(loader_net::fetch_module(
            identity.clone(),
            fetch.clone(),
            reactor,
            client,
            cache,
        )))
    }
}

impl ModuleLoader for RtModuleLoader {
    fn resolve(
        &self,
        specifier: &str,
        referrer: &str,
        _kind: ResolutionKind,
    ) -> deno_core::ModuleResolveResponse {
        let url = resolve_specifier(&self.root, &self.import_map, specifier, referrer)
            .map_err(loader_error)?;
        ModuleSpecifier::parse(&url).map_err(loader_error)
    }

    fn load(
        &self,
        module_specifier: &ModuleSpecifier,
        _maybe_referrer: Option<&ModuleLoadReferrer>,
        _options: ModuleLoadOptions,
    ) -> ModuleLoadResponse {
        if let Some(source) = self.virtuals.borrow().get(module_specifier.as_str()) {
            return ModuleLoadResponse::Sync(Ok(source_module(source, module_specifier)));
        }
        let original = is_original(module_specifier);
        let requested = if original {
            strip_query(module_specifier)
        } else {
            module_specifier.clone()
        };
        if !original {
            if let Some(names) = self.mocks.borrow().get(requested.as_str()) {
                return ModuleLoadResponse::Sync(Ok(source_module(
                    &proxy_source(requested.as_str(), names),
                    module_specifier,
                )));
            }
        }
        match requested.scheme() {
            "file" => {
                ModuleLoadResponse::Sync(load_file(&self.root, self.assets, module_specifier))
            }
            "http" | "https" => self.load_remote(module_specifier, &requested),
            other => ModuleLoadResponse::Sync(Err(loader_error(format!(
                "unsupported module scheme `{other}`: {requested}"
            )))),
        }
    }
}

fn source_module(source: &str, specifier: &ModuleSpecifier) -> ModuleSource {
    ModuleSource::new(
        ModuleType::JavaScript,
        ModuleSourceCode::String(source.to_string().into()),
        specifier,
        None,
    )
}

fn is_original(specifier: &ModuleSpecifier) -> bool {
    specifier
        .query()
        .is_some_and(|query| query.contains(ORIGINAL_QUERY))
}

fn strip_query(specifier: &ModuleSpecifier) -> ModuleSpecifier {
    let mut clean = specifier.clone();
    clean.set_query(None);
    clean.set_fragment(None);
    clean
}

async fn no_reactor() -> Result<ModuleSource, ModuleLoaderError> {
    Err(loader_error(
        "network module loading needs the runtime reactor, which is not attached",
    ))
}

fn load_file(
    root: &Path,
    assets: Assets,
    specifier: &ModuleSpecifier,
) -> Result<ModuleSource, ModuleLoaderError> {
    let path_specifier = strip_query(specifier);
    let path = path_specifier
        .to_file_path()
        .map_err(|_| loader_error(format!("invalid file URL: {specifier}")))?;
    let (path, source) = match assets.get_bytes(root, &path) {
        Some(bytes) => {
            let source = std::str::from_utf8(bytes)
                .map_err(|_| loader_error(format!("{} is not UTF-8", path.display())))?;
            (path, source.to_string())
        }
        None => {
            let path = resolve_existing(&path)?;
            let source = read_source(&path)?;
            (path, source)
        }
    };
    let code = if is_jsx(&path) {
        transform_jsx(&source, &path)?
    } else {
        source
    };

    Ok(ModuleSource::new(
        ModuleType::JavaScript,
        ModuleSourceCode::String(code.into()),
        specifier,
        None,
    ))
}

fn resolve_existing(path: &Path) -> Result<PathBuf, ModuleLoaderError> {
    if path.exists() {
        return Ok(path.to_path_buf());
    }
    probe_jsx(path)
        .ok_or_else(|| loader_error(format!("failed to read {}: no such file", path.display())))
}

fn probe_jsx(path: &Path) -> Option<PathBuf> {
    let candidate = match path.extension().and_then(|ext| ext.to_str()) {
        None | Some("js") => path.with_extension("jsx"),
        Some(_) => return None,
    };
    candidate.exists().then_some(candidate)
}

fn read_source(path: &Path) -> Result<String, ModuleLoaderError> {
    std::fs::read_to_string(path)
        .map_err(|e| loader_error(format!("failed to read {}: {e}", path.display())))
}

fn is_jsx(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsx")
}

/// Transform JSX with the automatic runtime. `name` is the module's source
/// name — the on-disk path for a `file:` module, the final URL for a remote
/// one — and doubles as the source-map path so a transformed frame maps back
/// to its original source.
pub(crate) fn transform_jsx(source: &str, name: &Path) -> Result<String, ModuleLoaderError> {
    transform_jsx_with(source, name, "rt:ui")
}

pub(crate) fn transform_jsx_with(
    source: &str,
    name: &Path,
    import_source: &str,
) -> Result<String, ModuleLoaderError> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::jsx()).parse();
    if parsed.fatal_error || !parsed.diagnostics.is_empty() {
        return Err(loader_error(format!(
            "JSX syntax error: {}",
            join_errors(&parsed.diagnostics)
        )));
    }
    let mut program = parsed.program;
    transform_program(&allocator, name, import_source, &mut program)
}

fn transform_program<'a>(
    allocator: &'a Allocator,
    name: &Path,
    import_source: &str,
    program: &mut Program<'a>,
) -> Result<String, ModuleLoaderError> {
    let scoping = SemanticBuilder::new()
        .build(program)
        .semantic
        .into_scoping();
    let transformer = Transformer::new(allocator, name, &jsx_options(import_source));
    let result = transformer.build_with_scoping(scoping, program);
    if !result.diagnostics.is_empty() {
        return Err(loader_error(format!(
            "JSX transform error: {}",
            join_errors(&result.diagnostics)
        )));
    }
    Ok(with_source_map(program, name))
}

fn with_source_map(program: &Program<'_>, name: &Path) -> String {
    let options = CodegenOptions {
        source_map_path: Some(name.to_path_buf()),
        ..CodegenOptions::default()
    };
    let output = Codegen::new().with_options(options).build(program);
    let Some(map) = output.map else {
        return output.code;
    };
    inline_source_map(&output.code, &map.to_data_url())
}

/// V8 exposes a module's `sourceMappingURL` to the embedder; `deno_core` reads
/// it back through `Source::get_source_mapping_url` and applies it to stack
/// frames, so an inline `data:` map is what makes a transformed `.jsx` frame
/// report its original line (the `SourceMapper` decodes `data:` URLs itself).
fn inline_source_map(code: &str, data_url: &str) -> String {
    format!("{code}\n//# sourceMappingURL={data_url}\n")
}

fn jsx_options(import_source: &str) -> TransformOptions {
    TransformOptions {
        jsx: JsxOptions {
            jsx_plugin: true,
            runtime: JsxRuntime::Automatic,
            import_source: Some(import_source.to_string()),
            development: false,
            ..JsxOptions::disable()
        },
        ..TransformOptions::default()
    }
}

fn join_errors(errors: &[impl std::fmt::Display]) -> String {
    errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}
