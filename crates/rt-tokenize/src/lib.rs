//! Tokenizer front-end for token classification.
//!
//! A token classifier predicts per token; a caller that needs substrings of the
//! original text needs the token's byte range. The JS tokenizers do not expose
//! `offset_mapping`, so the offsets come from the same `tokenizer.json` the
//! Python fast tokenizer reads, through the Rust `tokenizers` crate.

use std::cell::RefCell;
use std::collections::HashMap;

use serde::Serialize;
use tokenizers::{Tokenizer, TruncationParams};

pub mod plugin;

#[derive(Default)]
pub struct TokenizerCache {
    next: u32,
    open: HashMap<u32, Tokenizer>,
}

thread_local! {
    static CACHE: RefCell<TokenizerCache> = RefCell::new(TokenizerCache::default());
}

/// `{ ids, attention_mask, offsets }`, one entry per token.
#[derive(Debug, Serialize)]
pub struct EncodingReply {
    ids: Vec<u32>,
    attention_mask: Vec<u32>,
    offsets: Vec<[u32; 2]>,
}

/// Load a `tokenizer.json` and return its handle.
pub fn open(path: &str) -> Result<u32, String> {
    let tokenizer = Tokenizer::from_file(path)
        .map_err(|error| format!("cannot load tokenizer {path}: {error}"))?;
    Ok(CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.next += 1;
        let handle = cache.next;
        cache.open.insert(handle, tokenizer);
        handle
    }))
}

/// Encode one text to ids, mask and char offsets.
///
/// `max_length` counts special tokens, matching Hugging Face `truncation=True`;
/// zero disables truncation.
pub fn encode(handle: u32, text: &str, max_length: u32) -> Result<EncodingReply, String> {
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let tokenizer = cache
            .open
            .get_mut(&handle)
            .ok_or_else(|| format!("no open tokenizer {handle}"))?;
        tokenizer
            .with_truncation(truncation(max_length))
            .map_err(|error| format!("cannot set truncation: {error}"))?;
        let encoding = tokenizer
            .encode(text, true)
            .map_err(|error| format!("cannot encode text: {error}"))?;
        Ok(EncodingReply {
            ids: encoding.get_ids().to_vec(),
            attention_mask: encoding.get_attention_mask().to_vec(),
            offsets: char_offsets(text, encoding.get_offsets()),
        })
    })
}

/// Drop a tokenizer and release its memory.
pub fn close(handle: u32) -> bool {
    CACHE.with(|cell| cell.borrow_mut().open.remove(&handle).is_some())
}

/// The Rust tokenizer reports byte offsets; a caller slicing the original text
/// needs character indices, which is what Hugging Face's `offset_mapping` gives.
fn char_offsets(text: &str, offsets: &[(usize, usize)]) -> Vec<[u32; 2]> {
    let starts: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
    offsets
        .iter()
        .map(|(start, end)| [char_index(&starts, *start), char_index(&starts, *end)])
        .collect()
}

fn char_index(starts: &[usize], offset: usize) -> u32 {
    starts.partition_point(|byte| *byte < offset) as u32
}

fn truncation(max_length: u32) -> Option<TruncationParams> {
    (max_length > 0).then(|| TruncationParams {
        max_length: max_length as usize,
        ..TruncationParams::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
        "version": "1.0",
        "truncation": null,
        "padding": null,
        "added_tokens": [],
        "normalizer": null,
        "pre_tokenizer": { "type": "Whitespace" },
        "post_processor": null,
        "decoder": null,
        "model": {
            "type": "WordLevel",
            "vocab": { "hello": 0, "world": 1, "[UNK]": 2 },
            "unk_token": "[UNK]"
        }
    }"#;

    fn fixture(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "jsrex-tokenize-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tokenizer.json");
        std::fs::write(&path, FIXTURE).unwrap();
        path
    }

    #[test]
    fn open_encode_close_round_trip() {
        let path = fixture("round-trip");
        let handle = open(path.to_str().unwrap()).unwrap();
        let reply = encode(handle, "hello world", 0).unwrap();
        assert_eq!(reply.ids, vec![0, 1]);
        assert_eq!(reply.attention_mask, vec![1, 1]);
        assert_eq!(reply.offsets, vec![[0, 5], [6, 11]]);
        assert!(close(handle));
        assert!(!close(handle));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn handles_are_monotonic_and_never_reused() {
        let path = fixture("handles");
        let first = open(path.to_str().unwrap()).unwrap();
        let second = open(path.to_str().unwrap()).unwrap();
        assert_eq!(second, first + 1);
        close(first);
        close(second);
        let third = open(path.to_str().unwrap()).unwrap();
        assert!(third > second);
        close(third);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_missing_file_reports_the_path() {
        let error = open("/definitely/not/a/tokenizer.json").unwrap_err();
        assert!(error.starts_with("cannot load tokenizer /definitely/not/a/tokenizer.json: "));
    }

    #[test]
    fn an_unknown_handle_is_not_found() {
        assert_eq!(
            encode(u32::MAX, "x", 0).unwrap_err(),
            "no open tokenizer 4294967295"
        );
    }
}
