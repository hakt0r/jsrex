const HALF = 0.5
const TAU = Math.PI * 2

const pack_mesh = (vertices, indices) => ({
  vertices: new Float32Array(vertices),
  indices: new Uint32Array(indices),
})

const push_vertex = (out, x, y, z, nx, ny, nz, u, v) => out.push(x, y, z, nx, ny, nz, u, v)

const push_quad = (vertices, indices, corners) => {
  const base = vertices.length / 8
  for (const corner of corners) push_vertex(vertices, ...corner)
  indices.push(base, base + 3, base + 2, base, base + 2, base + 1)
}

const CUBE_FACES = [
  { n: [1, 0, 0], u: [0, 0, -1], v: [0, 1, 0] },
  { n: [-1, 0, 0], u: [0, 0, 1], v: [0, 1, 0] },
  { n: [0, 1, 0], u: [1, 0, 0], v: [0, 0, -1] },
  { n: [0, -1, 0], u: [1, 0, 0], v: [0, 0, 1] },
  { n: [0, 0, 1], u: [1, 0, 0], v: [0, 1, 0] },
  { n: [0, 0, -1], u: [-1, 0, 0], v: [0, 1, 0] },
]

const corner = (face, offset, su, sv, u, v) => {
  const [nx, ny, nz] = face.n
  const [ux, uy, uz] = face.u
  const [vx, vy, vz] = face.v
  const px = nx * offset + (ux * su + vx * sv) * HALF
  const py = ny * offset + (uy * su + vy * sv) * HALF
  const pz = nz * offset + (uz * su + vz * sv) * HALF
  return [px, py, pz, nx, ny, nz, u, v]
}

const face_quad = (vertices, indices, face, offset) => {
  const corners = [
    corner(face, offset, -1, -1, 0, 0),
    corner(face, offset, -1, 1, 0, 1),
    corner(face, offset, 1, 1, 1, 1),
    corner(face, offset, 1, -1, 1, 0),
  ]
  push_quad(vertices, indices, corners)
}

export const cube = () => {
  const vertices = []
  const indices = []
  for (const face of CUBE_FACES) face_quad(vertices, indices, face, HALF)
  return pack_mesh(vertices, indices)
}

export const plane = () => {
  const vertices = []
  const indices = []
  face_quad(vertices, indices, { n: [0, 1, 0], u: [1, 0, 0], v: [0, 0, -1] }, 0)
  return pack_mesh(vertices, indices)
}

export const sphere = (segments = 12, rings = 8) => {
  const vertices = []
  const indices = []
  for (let r = 0; r <= rings; r++) {
    const phi = (r / rings) * Math.PI
    const y = Math.cos(phi)
    const radius = Math.sin(phi)
    for (let s = 0; s <= segments; s++) {
      const theta = (s / segments) * TAU
      const x = radius * Math.cos(theta)
      const z = radius * Math.sin(theta)
      push_vertex(vertices, x * HALF, y * HALF, z * HALF, x, y, z, s / segments, r / rings)
    }
  }
  for (let r = 0; r < rings; r++) {
    for (let s = 0; s < segments; s++) {
      const a = r * (segments + 1) + s
      const b = (r + 1) * (segments + 1) + s
      indices.push(a, a + 1, b, a + 1, b + 1, b)
    }
  }
  return pack_mesh(vertices, indices)
}

const side_strip = (vertices, indices, segments) => {
  const base = vertices.length / 8
  for (let s = 0; s <= segments; s++) {
    const theta = (s / segments) * TAU
    const x = Math.cos(theta)
    const z = Math.sin(theta)
    push_vertex(vertices, x * HALF, HALF, z * HALF, x, 0, z, s / segments, 0)
    push_vertex(vertices, x * HALF, -HALF, z * HALF, x, 0, z, s / segments, 1)
  }
  for (let s = 0; s < segments; s++) {
    const top = base + s * 2
    const bottom = top + 1
    const next_top = top + 2
    const next_bottom = top + 3
    indices.push(top, next_top, bottom, bottom, next_top, next_bottom)
  }
}

const cap = (vertices, indices, segments, sign) => {
  const base = vertices.length / 8
  const y = sign * HALF
  push_vertex(vertices, 0, y, 0, 0, sign, 0, 0.5, 0.5)
  for (let s = 0; s <= segments; s++) {
    const theta = (s / segments) * TAU
    const x = Math.cos(theta)
    const z = Math.sin(theta)
    push_vertex(vertices, x * HALF, y, z * HALF, 0, sign, 0, x * HALF + 0.5, z * HALF + 0.5)
  }
  for (let s = 0; s < segments; s++) {
    const cur = base + 1 + s
    const next = cur + 1
    if (sign > 0) indices.push(base, next, cur)
    else indices.push(base, cur, next)
  }
}

export const cylinder = (segments = 12) => {
  const vertices = []
  const indices = []
  side_strip(vertices, indices, segments)
  cap(vertices, indices, segments, 1)
  cap(vertices, indices, segments, -1)
  return pack_mesh(vertices, indices)
}
