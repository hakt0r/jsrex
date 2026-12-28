// grabs — facade over passive (display-global) and active (per-master) grab
// storage. Passive matching follows the X rule that Lock and Mod2 are ignored,
// and active grabs are consulted before passive grabs and focus delivery.

import { create_passive, passive_of, release_client_grabs as release_passive } from './grabs/passive.js'
import { create_active_grabs, release_client_grabs as release_active } from './grabs/active.js'

export {
  ANY_BUTTON,
  ANY_KEY,
  ANY_MODIFIER,
  create_passive,
  grab_button,
  grab_key,
  passive_of,
  ungrab_button,
  ungrab_key,
} from './grabs/passive.js'

export {
  active_keyboard,
  active_of,
  active_pointer,
  change_active_pointer,
  claim_button,
  claim_key,
  create_active_grabs,
  grab_keyboard,
  grab_pointer,
  grabbed_button,
  grabbed_key,
  grabbed_motion,
  keyboard_frozen,
  keyboard_frozen_for,
  pointer_frozen,
  pointer_frozen_for,
  pointer_motion_mask,
  pointer_owned_by,
  queue_key_event,
  queue_pointer_event,
  replay_keyboard,
  replay_pointer,
  thaw_keyboard,
  thaw_pointer,
  ungrab_keyboard,
  ungrab_pointer,
} from './grabs/active.js'

export const create_grabs = (passive = create_passive()) => create_active_grabs(passive)

export const release_client_grabs = (state, client) => {
  release_passive(state, client, passive_of(state))
  const masters = state.input?.masters
  if (masters instanceof Map && masters.size > 0) {
    for (const master of masters.values()) {
      if (master.grabs !== undefined && master.grabs !== null) release_active(state, client, master)
    }
    return
  }
  release_active(state, client)
}
