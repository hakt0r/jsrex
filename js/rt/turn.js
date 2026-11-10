// rt:turn — TURN (RFC 5766/8656) UDP relay.
//
//   import { turn } from 'rt:turn'
//   const allocation = await turn.allocate({ server, username, password })
//   const channel = await allocation.channel(peer)
//
// The implementation lives in `rt:stun` (the two protocols share the codec);
// this module pins the TURN-only specifier and its named surface.

import { turn, TurnAllocation, TurnChannel, TurnServer } from './stun.js'

export const allocate = turn.allocate
export const serve = turn.serve
export { turn, TurnAllocation, TurnChannel, TurnServer }
