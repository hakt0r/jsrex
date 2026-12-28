type Vec3 = [f32; 3];

pub fn view_proj(
    eye: Vec3,
    target: Vec3,
    up: Vec3,
    fov_y: f32,
    aspect: f32,
    near: f32,
    far: f32,
) -> [f32; 16] {
    let near = near.max(0.001);
    let far = far.max(near + 0.001);
    let fov = if fov_y.is_finite() {
        fov_y.clamp(0.01, 3.1)
    } else {
        0.95
    };
    let aspect = if aspect.is_finite() && aspect > 1e-4 {
        aspect
    } else {
        1.0
    };
    mul(perspective(fov, aspect, near, far), look_at(eye, target, up))
}

fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let f = 1.0 / (fov_y * 0.5).tan();
    let a = far / (near - far);
    let b = far * near / (near - far);
    [
        f / aspect,
        0.0,
        0.0,
        0.0,
        0.0,
        f,
        0.0,
        0.0,
        0.0,
        0.0,
        a,
        -1.0,
        0.0,
        0.0,
        b,
        0.0,
    ]
}

fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> [f32; 16] {
    let f = safe_normalize(sub(target, eye));
    let up = choose_up(f, up);
    let s = safe_normalize(cross(f, up));
    let u = cross(s, f);
    [
        s[0],
        u[0],
        -f[0],
        0.0,
        s[1],
        u[1],
        -f[1],
        0.0,
        s[2],
        u[2],
        -f[2],
        0.0,
        -dot(s, eye),
        -dot(u, eye),
        dot(f, eye),
        1.0,
    ]
}

fn choose_up(forward: Vec3, up: Vec3) -> Vec3 {
    let s = cross(forward, up);
    if length(s) > 1e-6 {
        return up;
    }
    let fallback: Vec3 = [0.0, 0.0, 1.0];
    if length(cross(forward, fallback)) > 1e-6 {
        fallback
    } else {
        [1.0, 0.0, 0.0]
    }
}

fn mul(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for k in 0..4 {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(v: Vec3) -> f32 {
    dot(v, v).sqrt()
}

fn safe_normalize(v: Vec3) -> Vec3 {
    let len = length(v);
    if len > 1e-6 && len.is_finite() {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 0.0, 0.0]
    }
}
