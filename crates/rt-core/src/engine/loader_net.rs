use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use deno_core::error::ModuleLoaderError;
use deno_core::{ModuleSource, ModuleSourceCode, ModuleSpecifier, ModuleType};
use rt_http::ClientConfig;
use rt_net::{FetchRequest, FetchedResponse};
use rt_ring::Reactor;

use super::loader::transform_jsx;

const MAX_REDIRECTS: usize = 10;

#[derive(Clone)]
pub(crate) struct CachedRemote {
    pub(crate) found: String,
    pub(crate) source: String,
}

/// Fetch a remote module through the runtime's single reactor and TLS client,
/// caching the source within this run so a URL is fetched at most once.
///
/// `identity` is the URL V8 registers the module under (it carries the
/// `?jsrex_original=1` marker for `importOriginal`); `fetch` is the URL to
/// request, with that marker stripped.
pub(crate) async fn fetch_module(
    identity: ModuleSpecifier,
    fetch: ModuleSpecifier,
    reactor: Arc<Reactor>,
    client: ClientConfig,
    cache: Rc<RefCell<HashMap<String, CachedRemote>>>,
) -> Result<ModuleSource, ModuleLoaderError> {
    let key = fetch.as_str().to_string();
    let cached = cache.borrow().get(&key).cloned();
    if let Some(hit) = cached {
        return build_source(&identity, &hit.found, hit.source);
    }
    let (found, source) = follow_redirects(&reactor, &client, &key).await?;
    let entry = CachedRemote {
        found: found.clone(),
        source: source.clone(),
    };
    let mut cache = cache.borrow_mut();
    cache.insert(key, entry.clone());
    cache.insert(found.clone(), entry);
    build_source(&identity, &found, source)
}

async fn follow_redirects(
    reactor: &Arc<Reactor>,
    client: &ClientConfig,
    url: &str,
) -> Result<(String, String), ModuleLoaderError> {
    let mut current = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let response = fetch_once(reactor, client, &current).await?;
        let target = redirect_target(&response, &current)?;
        if let Some(next) = target {
            response.release(reactor);
            current = next;
            continue;
        }
        let source = decode(response.body_bytes(reactor))?;
        response.release(reactor);
        return Ok((current, source));
    }
    Err(loader_error(format!("too many redirects fetching {url}")))
}

async fn fetch_once(
    reactor: &Arc<Reactor>,
    client: &ClientConfig,
    url: &str,
) -> Result<FetchedResponse, ModuleLoaderError> {
    let request = FetchRequest::get(url);
    let specifier = ModuleSpecifier::parse(url).map_err(loader_error)?;
    let response = match specifier.scheme() {
        "https" => rt_http::fetch_with_config(reactor, &request, client.clone()).await,
        "http" => rt_net::fetch_with(reactor, &request).await,
        other => {
            return Err(loader_error(format!(
                "unsupported module scheme `{other}`: {url}"
            )))
        }
    };
    response.map_err(|e| loader_error(format!("failed to fetch module {url}: {e}")))
}

fn redirect_target(
    response: &FetchedResponse,
    current: &str,
) -> Result<Option<String>, ModuleLoaderError> {
    if !is_redirect(response.status) {
        return Ok(None);
    }
    let location = response.headers.get_str("location").ok_or_else(|| {
        loader_error(format!(
            "redirect {} without a Location header",
            response.status
        ))
    })?;
    let base = ModuleSpecifier::parse(current).map_err(loader_error)?;
    base.join(location)
        .map(|url| Some(url.to_string()))
        .map_err(|e| loader_error(format!("bad redirect target {location:?}: {e}")))
}

fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn decode(bytes: Vec<u8>) -> Result<String, ModuleLoaderError> {
    String::from_utf8(bytes).map_err(|e| loader_error(format!("module source is not UTF-8: {e}")))
}

fn build_source(
    specifier: &ModuleSpecifier,
    found: &str,
    source: String,
) -> Result<ModuleSource, ModuleLoaderError> {
    let code = ModuleSourceCode::String(module_code(found, source)?.into());
    match ModuleSpecifier::parse(found) {
        Ok(found_url) => Ok(ModuleSource::new_with_redirect(
            ModuleType::JavaScript,
            code,
            specifier,
            &found_url,
            None,
        )),
        Err(_) => Ok(ModuleSource::new(
            ModuleType::JavaScript,
            code,
            specifier,
            None,
        )),
    }
}

/// A remote module is JSX-transformed when its final URL names a `.jsx` file —
/// the same scope as local files (ADR-0003). Plain `.js`/`.mjs` pass through
/// untouched, so a remote `.jsx` behaves exactly like one on disk.
fn module_code(found: &str, source: String) -> Result<String, ModuleLoaderError> {
    if is_jsx_url(found) {
        return transform_jsx(&source, Path::new(found));
    }
    Ok(source)
}

fn is_jsx_url(url: &str) -> bool {
    url.split(['?', '#'])
        .next()
        .is_some_and(|path| path.ends_with(".jsx"))
}

fn loader_error(msg: impl std::fmt::Display) -> ModuleLoaderError {
    ModuleLoaderError::generic(msg.to_string())
}
