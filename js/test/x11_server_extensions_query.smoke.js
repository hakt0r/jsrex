// Extension routing: every registered extension is advertised with the right
// event/error bases and answers its own version probe.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { EXTENSIONS } from 'rt:x11/server/protocol/extensions.js'
import { named_body, open_ext_client as open_client, request, send, u16, u32 } from './x11_server_harness.js'

const VERSIONS = {
  'BIG-REQUESTS': { minor: 0, body: [] },
  XFIXES: { minor: 0, body: [...u32(6), ...u32(0)] },
  DAMAGE: { minor: 0, body: [...u32(1), ...u32(1)] },
  XInputExtension: { minor: 47, body: [...u16(2), ...u16(4)] },
  DRI3: { minor: 0, body: [...u32(1), ...u32(4)] },
  RENDER: { minor: 0, body: [...u32(0), ...u32(11)] },
  PRESENT: { minor: 0, body: [...u32(1), ...u32(4)] },
  SHAPE: { minor: 0, body: [] },
  Composite: { minor: 0, body: [...u32(0), ...u32(4)] },
  RANDR: { minor: 0, body: [...u32(1), ...u32(6)] },
  'MIT-SHM': { minor: 0, body: [...u16(1), ...u16(2)] },
  SYNC: { minor: 0, body: [] },
  XKEYBOARD: { minor: 0, body: [...u16(1), ...u16(0)] },
  GLX: { minor: 7, body: [...u32(1), ...u32(4)] },
  XTEST: { minor: 0, body: [] },
  'XC-MISC': { minor: 0, body: [] },
  Xinerama: { minor: 0, body: [...u16(1), ...u16(0)] },
  'X-Resource': { minor: 0, body: [...u16(1), ...u16(2)] },
  'XFree86-VidModeExtension': { minor: 0, body: [] },
}

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const assert_reply = (output, name) => {
  assert.ok(output !== null, `${name} produced a reply`)
  const bytes = output.bytes
  assert.equal(bytes[0], 1, `${name} reply starts with 1`)
  assert.equal(bytes.length % 4, 0, `${name} reply length is word aligned`)
  return bytes
}

const reported_major = (name, bytes) => {
  if (name === 'BIG-REQUESTS') return null
  return view_of(bytes).getUint32(8, true)
}

await test('every extension advertises its routing and answers its version probe', () => {
  for (const wire of EXTENSIONS) {
    const { state, client } = open_client()
    const entry = state.byName.get(wire.name)
    assert.ok(entry !== undefined, `${wire.name} is installed`)

    const query = assert_reply(
      send(state, client, request(CORE.QueryExtension, 0, named_body(wire.name))),
      wire.name,
    )
    assert.equal(query[8], 1, `${wire.name} is present`)
    assert.equal(query[9], entry.major, `${wire.name} major opcode`)
    assert.equal(query[10], entry.firstEvent, `${wire.name} firstEvent`)
    assert.equal(query[11], entry.firstError, `${wire.name} firstError`)

    const plan = VERSIONS[wire.name]
    assert.ok(plan !== undefined, `${wire.name} has a version probe plan`)
    const version = assert_reply(
      send(state, client, request(entry.major, plan.minor, plan.body)),
      `${wire.name} version`,
    )

    const major = reported_major(wire.name, version)
    if (wire.version[0] > 0) assert.ok(major > 0, `${wire.name} reports a positive major`)
  }
})
