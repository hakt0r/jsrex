struct CompositeU {
    clear: vec4<f32>,
    params: vec4<f32>,
    screen: vec4<f32>,
    misc: vec4<u32>,
}

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var bloom_tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> u: CompositeU;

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

fn aces(color: vec3<f32>) -> vec3<f32> {
    let x = color;
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn luma(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.299, 0.587, 0.114));
}

fn background(uv: vec2<f32>) -> vec3<f32> {
    let clear = u.clear.rgb;
    let base = clear * (0.55 + 0.45 * (1.0 - uv.y));
    let horizon = exp(-pow((uv.y - 0.62) / 0.22, 2.0)) * (0.10 + 0.05 * sin(u.params.y * 0.7));
    return base + horizon * (clear * 1.5 + vec3<f32>(0.02, 0.015, 0.05));
}

fn scene_hdr(uv: vec2<f32>, bloom: bool) -> vec3<f32> {
    let sampled = textureSample(scene_tex, samp, uv);
    let bg = background(uv);
    var color = mix(bg, sampled.rgb, clamp(sampled.a, 0.0, 1.0));
    if (bloom) {
        color += textureSample(bloom_tex, samp, uv).rgb * u.params.z;
    }
    return color * u.params.x;
}

@fragment
fn fs_main(input: VsOut) -> @location(0) vec4<f32> {
    let flags = u.misc.x;
    let bloom = (flags & 1u) != 0u;
    let uv = input.uv;
    let center = aces(scene_hdr(uv, bloom));
    var color = center;
    if ((flags & 8u) != 0u) {
        let texel = vec2<f32>(1.0 / max(u.screen.x, 1.0), 1.0 / max(u.screen.y, 1.0));
        let east = aces(scene_hdr(uv + vec2<f32>(texel.x, 0.0), bloom));
        let west = aces(scene_hdr(uv - vec2<f32>(texel.x, 0.0), bloom));
        let north = aces(scene_hdr(uv + vec2<f32>(0.0, texel.y), bloom));
        let south = aces(scene_hdr(uv - vec2<f32>(0.0, texel.y), bloom));
        let lo = min(luma(center), min(min(luma(east), luma(west)), min(luma(north), luma(south))));
        let hi = max(luma(center), max(max(luma(east), luma(west)), max(luma(north), luma(south))));
        let blend = clamp((hi - lo) * 1.5, 0.0, 0.6);
        color = mix(center, (east + west + north + south) * 0.25, blend);
    }
    if ((flags & 2u) != 0u) {
        let scan = 0.92 + 0.08 * sin(uv.y * u.screen.y * 3.14159265);
        color *= scan;
    }
    if ((flags & 4u) != 0u) {
        let p = uv * 2.0 - vec2<f32>(1.0);
        color *= 1.0 - 0.30 * clamp(dot(p, p) * 0.5, 0.0, 1.0);
    }
    if (u.screen.z < 0.5) {
        color = pow(max(color, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    }
    return vec4<f32>(color, 1.0);
}
