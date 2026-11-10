use super::support::{js_string, run_bounded, unique_dir};

/// `op_core_tokenize_*` must hand back the character offsets the Python fast
/// tokenizer reports, because a mis-aligned span redacts the wrong characters.
/// A generated WordLevel tokenizer keeps the fixture in the test.
#[test]
fn tokenizer_offsets_and_truncation() {
    let dir = unique_dir("tokenize");
    let path = dir.join("tokenizer.json");
    std::fs::write(&path, FIXTURE).expect("write tokenizer fixture");
    run_bounded("tokenize", &body(&path.to_string_lossy()));
}

fn body(path: &str) -> String {
    format!(
        r#"
const path = {path}
const handle = Deno.core.ops.op_core_tokenize_open(path)
const spec = Deno.core.ops.op_core_tokenize_encode(handle, 'hello world', 512)

eq(spec.ids.join(','), '1,3,4,2', 'ids include the template specials')
eq(spec.attention_mask.join(','), '1,1,1,1', 'attention mask is per token')
eq(JSON.stringify(spec.offsets), '[[0,0],[0,5],[6,11],[0,0]]', 'offsets are byte ranges')
eq(Deno.core.ops.op_core_tokenize_encode(handle, 'hello world', 3).ids.length, 3, 'max_length counts specials')
eq(Deno.core.ops.op_core_tokenize_encode(handle, 'hello world', 0).ids.length, 4, 'zero disables truncation')
eq(Deno.core.ops.op_core_tokenize_encode(handle, 'xenoglossy', 512).ids.join(','), '1,0,2', 'unknown words map to unk')
eq(JSON.stringify(Deno.core.ops.op_core_tokenize_encode(handle, 'héllo world', 512).offsets), '[[0,0],[0,5],[6,11],[0,0]]', 'offsets are characters, not utf-8 bytes')
eq(Deno.core.ops.op_core_tokenize_close(handle), true, 'close drops the handle')
eq(Deno.core.ops.op_core_tokenize_close(handle), false, 'close is idempotent')
const missing = (() => {{ try {{ Deno.core.ops.op_core_tokenize_open(path + '.nope'); return null }} catch (error) {{ return error }} }})()
ok(missing instanceof Error, 'a missing tokenizer is an error, not a panic')
"#,
        path = js_string(path),
    )
}

const FIXTURE: &str = r#"{
  "version": "1.0",
  "truncation": null,
  "padding": null,
  "added_tokens": [
    {"id": 0, "content": "[UNK]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
    {"id": 1, "content": "[CLS]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
    {"id": 2, "content": "[SEP]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true}
  ],
  "normalizer": null,
  "pre_tokenizer": {"type": "Whitespace"},
  "post_processor": {
    "type": "TemplateProcessing",
    "single": [
      {"SpecialToken": {"id": "[CLS]", "type_id": 0}},
      {"Sequence": {"id": "A", "type_id": 0}},
      {"SpecialToken": {"id": "[SEP]", "type_id": 0}}
    ],
    "pair": [
      {"SpecialToken": {"id": "[CLS]", "type_id": 0}},
      {"Sequence": {"id": "A", "type_id": 0}},
      {"SpecialToken": {"id": "[SEP]", "type_id": 0}},
      {"Sequence": {"id": "B", "type_id": 0}},
      {"SpecialToken": {"id": "[SEP]", "type_id": 0}}
    ],
    "special_tokens": {
      "[CLS]": {"id": "[CLS]", "ids": [1], "tokens": ["[CLS]"]},
      "[SEP]": {"id": "[SEP]", "ids": [2], "tokens": ["[SEP]"]}
    }
  },
  "decoder": null,
  "model": {
    "type": "WordLevel",
    "vocab": {"[UNK]": 0, "[CLS]": 1, "[SEP]": 2, "hello": 3, "world": 4},
    "unk_token": "[UNK]"
  }
}"#;
