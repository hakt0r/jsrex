use rt_gfx::font;
use rt_gfx::frame::parse_frame;
use rt_gfx::input::{key_name, InputState, PadReading};
use rt_gfx::mesh::parse_mesh;

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_f32(bytes: &mut Vec<u8>, value: f32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_vec(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        push_f32(bytes, *value);
    }
}

fn frame_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0x3146_474E);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 2);
    push_u32(&mut bytes, 15);
    push_u32(&mut bytes, text.len() as u32);
    push_u32(&mut bytes, 0);
    push_vec(&mut bytes, &[1.0, 2.0, 3.0, 4.0]);
    push_vec(&mut bytes, &[0.1, 0.2, 0.3, 0.4]);
    push_vec(&mut bytes, &[0.0, 1.0, 0.0, 1.0]);
    push_vec(&mut bytes, &[0.1, 0.1, 0.2, 0.3]);
    push_f32(&mut bytes, 1.5);
    push_vec(&mut bytes, &[0.0, 0.0, 0.0]);
    push_vec(&mut bytes, &[0.0, 0.0, 1.0, 1.0]);
    push_vec(&mut bytes, &[1.0, 2.0, 3.0, 0.0]);
    push_vec(&mut bytes, &[0.0, 0.0, 0.0, 0.0]);
    push_vec(&mut bytes, &[0.0, 1.0, 0.0, 0.0]);
    push_vec(&mut bytes, &[0.95, 0.1, 500.0, 0.0]);
    push_u32(&mut bytes, 7);
    push_u32(&mut bytes, 3);
    push_vec(&mut bytes, &[1.0, 0.5, 0.25, 1.0]);
    for value in 0..16 {
        push_f32(&mut bytes, value as f32);
    }
    push_vec(&mut bytes, &[0.5, 2.0, 3.0, 0.0]);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0xff00_00ff);
    push_vec(&mut bytes, &[0.1, 0.2, 0.3, 0.4]);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    let text_start = bytes.len() + 32;
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 0x00ff_00ff);
    push_vec(&mut bytes, &[0.5, 0.6, 0.05, 0.0]);
    push_u32(&mut bytes, text_start as u32);
    push_u32(&mut bytes, text.len() as u32);
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

#[test]
fn parses_a_full_frame_and_normalizes_text_offsets() {
    let frame = parse_frame(&frame_bytes("GO")).expect("frame parses");
    assert_eq!(frame.flags, 15);
    assert_eq!(frame.clear, [1.0, 2.0, 3.0, 4.0]);
    assert_eq!(frame.time, 1.5);
    assert_eq!(frame.views.len(), 1);
    assert_eq!(frame.views[0].lens, [0.95, 0.1, 500.0, 0.0]);
    assert_eq!(frame.instances.len(), 1);
    assert_eq!(frame.instances[0].mesh, 7);
    assert_eq!(frame.instances[0].model[15], 15.0);
    assert_eq!(frame.instances[0].emissive, 0.5);
    assert_eq!(frame.instances[0].kind, 2.0);
    assert_eq!(frame.instances[0].style, 3.0);
    assert_eq!(frame.overlays.len(), 2);
    assert_eq!(frame.overlays[0].kind, 0);
    assert_eq!(frame.overlays[1].kind, 1);
    assert_eq!(frame.overlays[1].text_offset, 0);
    assert_eq!(frame.overlays[1].text_len, 2);
    assert_eq!(frame.text, "GO");
}

#[test]
fn rejects_malformed_frames() {
    let good = frame_bytes("GO");
    let mut bad_magic = good.clone();
    bad_magic[0] = 0;
    assert!(parse_frame(&bad_magic).is_err());
    let mut bad_version = good.clone();
    bad_version[4] = 2;
    assert!(parse_frame(&bad_version).is_err());
    let mut too_many_views = good.clone();
    too_many_views[8] = 9;
    assert!(parse_frame(&too_many_views).is_err());
    let truncated = &good[..good.len() - 1];
    assert!(parse_frame(truncated).is_err());
    let mut trailing = good.clone();
    trailing.push(0);
    assert!(parse_frame(&trailing).is_err());
    let mut bad_kind = good.clone();
    bad_kind[112 + 80 + 104] = 9;
    assert!(parse_frame(&bad_kind).is_err());
}

fn mesh_bytes(vertex_count: u32, index_count: u32, indices: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, vertex_count);
    push_u32(&mut bytes, index_count);
    for value in 0..vertex_count * 8 {
        push_f32(&mut bytes, value as f32);
    }
    for index in indices {
        push_u32(&mut bytes, *index);
    }
    bytes
}

#[test]
fn parses_meshes_and_rejects_out_of_range_indices() {
    let good = mesh_bytes(3, 3, &[0, 1, 2]);
    let mesh = parse_mesh(&good).expect("mesh parses");
    assert_eq!(mesh.vertices.len(), 24);
    assert_eq!(mesh.indices, vec![0, 1, 2]);
    let mut bad_index = mesh_bytes(3, 3, &[0, 1, 5]);
    bad_index[8 + 3 * 32] = 5;
    assert!(parse_mesh(&bad_index).is_err());
    assert!(parse_mesh(&mesh_bytes(0, 0, &[])).is_err());
    assert!(parse_mesh(&mesh_bytes(3, 3, &[0, 1, 2])[..20]).is_err());
    let mut oversized = mesh_bytes(3, 3, &[0, 1, 2]);
    oversized.extend_from_slice(&[0, 0, 0, 0]);
    assert!(parse_mesh(&oversized).is_err());
}

#[test]
fn font_atlas_covers_ascii_and_middle_dot() {
    assert_eq!(font::glyph_count(), 96);
    assert_eq!(font::glyph_index('A'), Some(33));
    assert_eq!(font::glyph_index('a'), Some(65));
    assert_eq!(font::glyph_index(' '), Some(0));
    assert_eq!(font::glyph_index('·'), Some(95));
    assert_eq!(font::glyph_index('é'), None);
    let atlas = font::build_atlas();
    assert_eq!(atlas.len(), font::row_stride() * font::ATLAS_H as usize);
    assert!(atlas.iter().filter(|byte| **byte > 0).count() > 200);
    let uv = font::cell_uv(95);
    assert!(uv.iter().all(|value| (0.0..=1.0).contains(value)));
}

#[test]
fn input_state_emits_edges_once_and_serializes_pads() {
    let mut state = InputState::default();
    state.set_size(1280, 720);
    state.key_down("KeyW".to_owned(), false);
    state.key_down("KeyW".to_owned(), false);
    state.apply_pads(&[PadReading { id: 1, lx: 0.5, ..Default::default() }], &[(1, "start")]);
    let first: serde_json::Value = serde_json::from_str(&state.poll_json().expect("json"))
        .expect("parse");
    assert_eq!(first["keys"], serde_json::json!(["KeyW"]));
    assert_eq!(first["pressed"], serde_json::json!(["KeyW"]));
    assert_eq!(first["pads"][0]["connected"], true);
    assert_eq!(first["pads"][0]["pressed"], serde_json::json!(["start"]));
    let second: serde_json::Value = serde_json::from_str(&state.poll_json().expect("json"))
        .expect("parse");
    assert_eq!(second["pressed"], serde_json::json!([]));
    state.key_up("KeyW");
    let third: serde_json::Value = serde_json::from_str(&state.poll_json().expect("json"))
        .expect("parse");
    assert_eq!(third["keys"], serde_json::json!([]));
    assert_eq!(key_name(winit::keyboard::KeyCode::KeyW), "KeyW");
    assert_eq!(key_name(winit::keyboard::KeyCode::ArrowUp), "ArrowUp");
}
