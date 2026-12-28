struct BlurU {
    dir: vec4<f32>,
    params: vec4<f32>,
}

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: BlurU;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let corners = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    let xy = corners[index];
    var out: VsOut;
    out.pos = vec4<f32>(xy, 0.0, 1.0);
    out.uv = vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
    return out;
}

@fragment
fn fs_bright(input: VsOut) -> @location(0) vec4<f32> {
    let color = textureSample(tex, samp, input.uv).rgb;
    let peak = max(color.r, max(color.g, color.b));
    let threshold = u.params.y;
    let knee = max(peak - threshold, 0.0) / max(peak, 1e-4);
    return vec4<f32>(color * knee, 1.0);
}

@fragment
fn fs_blur(input: VsOut) -> @location(0) vec4<f32> {
    let step = u.dir.xy * u.params.x;
    var acc = textureSample(tex, samp, input.uv).rgb * 0.25;
    acc += textureSample(tex, samp, input.uv + step).rgb * 0.183;
    acc += textureSample(tex, samp, input.uv - step).rgb * 0.183;
    acc += textureSample(tex, samp, input.uv + step * 2.0).rgb * 0.122;
    acc += textureSample(tex, samp, input.uv - step * 2.0).rgb * 0.122;
    acc += textureSample(tex, samp, input.uv + step * 3.0).rgb * 0.054;
    acc += textureSample(tex, samp, input.uv - step * 3.0).rgb * 0.054;
    acc += textureSample(tex, samp, input.uv + step * 4.0).rgb * 0.016;
    acc += textureSample(tex, samp, input.uv - step * 4.0).rgb * 0.016;
    return vec4<f32>(acc, 1.0);
}
