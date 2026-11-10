use std::io;

use html5ever::tendril::TendrilSink;
use html5ever::{parse_document, parse_fragment, LocalName, Namespace, QualName};

use self::sink::{NodeKind, ParsedTree, Sink};
use crate::failed;

mod sink;

const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
const MAX_NODES: usize = 200_000;
const MAX_DEPTH: usize = 256;

pub(crate) fn op_web_parse_html(
    bytes: &[u8],
    mode: &str,
    namespace: &str,
    name: &str,
) -> Result<serde_json::Value, io::Error> {
    if bytes.len() > MAX_HTML_BYTES {
        return Err(failed(&format!(
            "HTML input is {} bytes; the parser limit is {MAX_HTML_BYTES}",
            bytes.len()
        )));
    }
    let html = std::str::from_utf8(bytes).map_err(|_| failed("HTML input is not valid UTF-8"))?;
    let tree = if mode == "document" {
        parse_html_document(html)
    } else {
        parse_html_fragment(html, namespace, name)
    };
    tree.into_events()
}

fn parse_html_document(html: &str) -> ParsedTree {
    parse_document(Sink::new(NodeKind::Document), Default::default()).one(html)
}

fn parse_html_fragment(html: &str, namespace: &str, name: &str) -> ParsedTree {
    let context = QualName::new(None, Namespace::from(namespace), LocalName::from(name));
    parse_fragment(
        Sink::new(NodeKind::Fragment),
        Default::default(),
        context,
        Vec::new(),
        true,
    )
    .one(html)
}
