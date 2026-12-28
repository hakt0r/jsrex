struct Globals {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    sun: vec4<f32>,
    ambient: vec4<f32>,
    fog: vec4<f32>,
    clear: vec4<f32>,
    misc: vec4<u32>,
    time: vec4<f32>,
}

struct Instance {
    model: mat4x4<f32>,
    tint: vec4<f32>,
    params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Globals;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
}

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tint: vec4<f32>,
    @location(4) params: vec4<f32>,
    @location(5) eye: vec3<f32>,
}

@vertex
fn vs_main(input: VsIn, @builtin(instance_index) instance_index: u32) -> VsOut {
    let inst = instances[u.misc.y + instance_index];
    let world = inst.model * vec4<f32>(input.pos, 1.0);
    let mask = u32(inst.params.z);
    let hidden = mask != 0u && (mask & u.misc.x) == 0u;
    let clip = select(u.view_proj * world, vec4<f32>(2.0, 2.0, 2.0, 1.0), hidden);
    var out: VsOut;
    out.clip = clip;
    out.world = world.xyz;
    out.normal = (inst.model * vec4<f32>(input.normal, 0.0)).xyz;
    out.uv = input.uv;
    out.tint = inst.tint;
    out.params = vec4<f32>(inst.params.x, inst.params.y, inst.params.w, 0.0);
    out.eye = u.eye.xyz;
    return out;
}

fn safe_dir(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    if (len > 1e-6) {
        return v / len;
    }
    return fallback;
}

fn fog_mix(color: vec3<f32>, world: vec3<f32>, eye: vec3<f32>) -> vec3<f32> {
    let dist = length(eye - world);
    let factor = clamp(1.0 - exp(-u.fog.a * dist), 0.0, 1.0);
    return mix(color, u.fog.rgb, factor);
}

fn lit_color(normal: vec3<f32>, world: vec3<f32>, eye: vec3<f32>, tint: vec3<f32>, emissive: f32) -> vec3<f32> {
    let n = safe_dir(normal, vec3<f32>(0.0, 1.0, 0.0));
    let l = safe_dir(u.sun.xyz, vec3<f32>(0.0, 1.0, 0.0));
    let v = safe_dir(eye - world, vec3<f32>(0.0, 0.0, 1.0));
    let half_lambert = dot(n, l) * 0.5 + 0.5;
    let sun = half_lambert * half_lambert * u.sun.w;
    let hemi = mix(u.ambient.rgb * 0.4, u.ambient.rgb, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    let rim = pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 3.0) * u.ambient.w;
    var color = tint * (hemi + vec3<f32>(sun) + vec3<f32>(rim));
    color += tint * emissive * 2.5;
    return color;
}

fn grid_color(world: vec3<f32>, tint: vec3<f32>) -> vec3<f32> {
    let p = world.xz / 2.0;
    let g = abs(fract(p - vec2<f32>(0.5)) - vec2<f32>(0.5)) / max(fwidth(p), vec2<f32>(1e-5));
    let line = 1.0 - min(min(g.x, g.y), 1.0);
    let pm = p / 5.0;
    let gm = abs(fract(pm - vec2<f32>(0.5)) - vec2<f32>(0.5)) / max(fwidth(pm), vec2<f32>(1e-5));
    let major = 1.0 - min(min(gm.x, gm.y), 1.0);
    let pulse = 0.75 + 0.25 * sin(u.time.x * 1.5);
    let base = vec3<f32>(0.015, 0.02, 0.035);
    return base + tint * (line * 0.35 + major * 1.0) * pulse;
}

fn hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + vec2<f32>(dot(q, q + vec2<f32>(45.32, 45.32)));
    return fract(r.x * r.y);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let w = f * f * (vec2<f32>(3.0, 3.0) - f * 2.0);
    let a = hash21(cell);
    let b = hash21(cell + vec2<f32>(1.0, 0.0));
    let c = hash21(cell + vec2<f32>(0.0, 1.0));
    let d = hash21(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

fn surface_coord(normal: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let n = safe_dir(normal, vec3<f32>(0.0, 1.0, 0.0));
    let tangent = safe_dir(cross(vec3<f32>(0.0, 1.0, 0.0), n), vec3<f32>(1.0, 0.0, 0.0));
    let wall = vec2<f32>(dot(world, tangent), world.y);
    let floor_factor = select(0.0, 1.0, abs(n.y) > 0.5);
    let p = mix(wall, world.xz, floor_factor);
    return vec3<f32>(p.x, p.y, floor_factor);
}

fn style_asphalt(p: vec2<f32>, time: f32, base: vec3<f32>) -> vec3<f32> {
    let low = vnoise(p * 0.32);
    let grain = vnoise(p * 3.2);
    let speck = hash21(floor(p * 11.0));
    let seam_p = p * 0.25 + vec2<f32>(low * 0.55, low * 0.35);
    let sf = abs(fract(seam_p) - vec2<f32>(0.5, 0.5));
    let crack = 1.0 - smoothstep(0.0, 0.02, min(sf.x, sf.y));
    let worn = smoothstep(0.55, 0.85, low);
    let puddle = smoothstep(0.8, 0.94, low);
    var shade = 0.5 + grain * 0.32 + speck * 0.16;
    shade = mix(shade, shade * 1.3, worn);
    shade = mix(shade, shade * 0.28, crack);
    var color = base * shade;
    color = mix(color, color * vec3<f32>(0.42, 0.52, 0.62), puddle * 0.8);
    let sheen = puddle * (0.4 + 0.25 * sin(time * 0.9 + p.x * 0.6 + p.y * 0.4));
    color += vec3<f32>(0.05, 0.08, 0.11) * sheen;
    return color;
}

fn style_concrete(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let low = vnoise(p * 0.38);
    let mid = vnoise(p * 2.1);
    let speck = hash21(floor(p * 9.0));
    let g = p / 2.5;
    let f = fract(g);
    let edge = min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y));
    let joint = 1.0 - smoothstep(0.0, 0.02, edge);
    let stain = smoothstep(0.58, 0.88, low);
    let crack = (1.0 - smoothstep(0.0, 0.02, abs(vnoise(p * 1.4 + vec2<f32>(3.0, 7.0)) - 0.5))) * smoothstep(0.35, 0.75, low);
    var shade = 0.62 + mid * 0.24 + speck * 0.12;
    shade = mix(shade, shade * 1.2, stain);
    shade = mix(shade, shade * 0.35, joint * 0.85);
    shade = mix(shade, shade * 0.3, crack);
    return base * shade;
}

fn style_brick(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let bp = p / vec2<f32>(0.55, 0.22);
    let row = floor(bp.y);
    let odd = select(0.0, 0.5, fract(row * 0.5) > 0.25);
    let shifted = vec2<f32>(bp.x + odd, bp.y);
    let cell = floor(shifted);
    let f = fract(shifted);
    let mx = min(f.x, 1.0 - f.x) * 0.55;
    let my = min(f.y, 1.0 - f.y) * 0.22;
    let mortar = 1.0 - smoothstep(0.0, 0.035, min(mx, my));
    let h = hash21(cell);
    let dark = select(0.0, 1.0, hash21(cell + vec2<f32>(17.0, 5.0)) > 0.93);
    let grime = vnoise(p * 0.4);
    var shade = 0.72 + h * 0.28;
    shade = mix(shade, 0.28, dark);
    shade = mix(shade, shade * 0.55, grime * 0.55);
    var color = base * shade;
    color = mix(color, vec3<f32>(0.16, 0.15, 0.14), mortar * 0.72);
    return color;
}

fn style_metal(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let panel = p / 2.0;
    let f = fract(panel);
    let edge = min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y)) * 2.0;
    let seam = 1.0 - smoothstep(0.0, 0.035, edge);
    let corner = min(f, vec2<f32>(1.0, 1.0) - f) * 2.0;
    let rd = length(corner);
    let rivet = 1.0 - smoothstep(0.035, 0.085, rd);
    let low = vnoise(p * 0.45);
    let streak = vnoise(vec2<f32>(p.x * 2.2, p.y * 0.25));
    let rust = clamp(smoothstep(0.58, 0.82, low) + smoothstep(0.72, 0.9, streak) * 0.7, 0.0, 1.0);
    var shade = 0.78;
    shade = mix(shade, shade * 1.35, rivet);
    shade = mix(shade, shade * 0.5, seam);
    var color = base * shade;
    let rust_color = vec3<f32>(0.32, 0.12, 0.04) * (0.55 + low * 0.6);
    color = mix(color, rust_color, rust * 0.85);
    return color;
}

fn style_dirt(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let big = vnoise(p * 0.22);
    let mid = vnoise(p * 0.85);
    let fine = vnoise(p * 2.8);
    let gravel = hash21(floor(p * 9.0));
    let n = big * 0.5 + mid * 0.3 + fine * 0.2;
    let tx = abs(fract(p.x / 6.0 + 0.5) - 0.5);
    let track = 1.0 - smoothstep(0.04, 0.11, tx);
    var shade = 0.42 + n * 0.58 + (gravel - 0.5) * 0.18;
    shade = mix(shade, shade * 1.22 + 0.03, track * 0.35);
    return base * shade;
}

fn window_color(k: f32) -> vec3<f32> {
    var color = vec3<f32>(1.0, 0.62, 0.25);
    if (k > 0.25) {
        color = vec3<f32>(0.25, 0.85, 1.0);
    }
    if (k > 0.5) {
        color = vec3<f32>(1.0, 0.32, 0.7);
    }
    if (k > 0.75) {
        color = vec3<f32>(0.2, 0.95, 0.75);
    }
    return color;
}

fn style_windows(p: vec2<f32>, time: f32, base: vec3<f32>) -> vec3<f32> {
    let cell_size = vec2<f32>(1.8, 2.4);
    let cell = floor(p / cell_size);
    let f = fract(p / cell_size);
    let glass_x = smoothstep(0.0, 0.04, f.x - 0.16) * smoothstep(0.0, 0.04, 0.84 - f.x);
    let glass_y = smoothstep(0.0, 0.04, f.y - 0.14) * smoothstep(0.0, 0.04, 0.84 - f.y);
    let glass = glass_x * glass_y;
    let r1 = hash21(cell);
    let r2 = hash21(cell + vec2<f32>(13.7, 5.2));
    let lit = select(0.0, 1.0, r1 > 0.6);
    let dead = select(0.0, 1.0, r1 > 0.94);
    let flicker = select(1.0, 0.55 + 0.45 * sin(time * (4.0 + r2 * 6.0) + r1 * 30.0), r2 > 0.78);
    let glow = lit * (1.0 - dead) * flicker * (0.55 + r2 * 0.45);
    let wcol = window_color(r2);
    var color = base * 0.55;
    color = mix(color, vec3<f32>(0.03, 0.05, 0.08), glass);
    color += wcol * glass * glow * 0.9;
    return color;
}

fn style_hazard(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let s = fract((p.x + p.y) * 0.8);
    let stripe = smoothstep(0.0, 0.04, s) * (1.0 - smoothstep(0.46, 0.5, s));
    let wear = vnoise(p * 1.6);
    let dark = vec3<f32>(0.03, 0.03, 0.035);
    var color = mix(dark + base * 0.12, base * 1.55, stripe);
    color *= 0.78 + wear * 0.3;
    return color;
}

fn style_ribbed(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let rib = 1.0 - abs(fract(p.x / 0.16) * 2.0 - 1.0);
    let low = vnoise(p * 0.4);
    let streak = vnoise(vec2<f32>(p.x * 2.0, p.y * 0.18));
    let rust = clamp(smoothstep(0.6, 0.85, low) + smoothstep(0.75, 0.93, streak) * 0.7, 0.0, 1.0);
    let shade = 0.52 + rib * 0.58;
    var color = base * shade;
    let rust_color = vec3<f32>(0.34, 0.13, 0.04) * (0.5 + low * 0.7);
    color = mix(color, rust_color, rust * 0.8);
    return color;
}

fn lit_surface(
    normal: vec3<f32>,
    world: vec3<f32>,
    eye: vec3<f32>,
    tint: vec3<f32>,
    emissive: f32,
    style: f32,
    time: f32,
    uv: vec2<f32>
) -> vec3<f32> {
    let base = lit_color(normal, world, eye, tint, emissive);
    if (style < 0.5) {
        return base;
    }
    let sc = surface_coord(normal, world);
    let p = sc.xy;
    if (style < 1.5) {
        return style_asphalt(p, time, base);
    }
    if (style < 2.5) {
        return style_concrete(p, base);
    }
    if (style < 3.5) {
        return style_brick(p, base);
    }
    if (style < 4.5) {
        return style_metal(p, base);
    }
    if (style < 5.5) {
        return style_dirt(p, base);
    }
    if (style < 6.5) {
        return style_windows(p, time, base);
    }
    if (style < 7.5) {
        return style_hazard(p, base);
    }
    if (style < 8.5) {
        return style_ribbed(p, base);
    }
    return base;
}

@fragment
fn fs_main(input: VsOut) -> @location(0) vec4<f32> {
    let tint = input.tint.rgb;
    let emissive = input.params.x;
    let kind = input.params.y;
    let style = input.params.z;
    var color: vec3<f32>;
    if (kind < 0.5) {
        color = lit_surface(input.normal, input.world, input.eye, tint, emissive, style, u.time.x, input.uv);
    } else if (kind < 1.5) {
        color = tint * (0.35 + 1.9 * emissive);
    } else {
        color = grid_color(input.world, tint);
    }
    color = fog_mix(color, input.world, input.eye);
    return vec4<f32>(color, 1.0);
}
