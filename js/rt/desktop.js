// rt:desktop — clipboard text, opening URLs/files, and notifications (Track F).
//
//   import { readText, writeText, open, notify } from 'rt:desktop'
//
//   await writeText('copied')
//   await open('https://example.com')
//   await notify({ title: 'Build', body: 'done' })
//
// Each export is one call over `core.op('op_os_*', …)`; this module reaches
// native code no other way. The native side (rt-os, Track F) talks to the
// desktop — the clipboard crate, the XDG portals, `org.freedesktop.Notifications`
// — and reports a headless machine (no display, no session bus) as a rejected
// promise, never a crash. Sending a notification is fire-and-forget: the portal
// deliberately gives no confirmation that it was shown.
//
// The loader maps `rt:desktop` to this file (rt-core::module_path).

/** The `op_os_*` names owned by Track F, mirroring `rt_os::ops`. */
export const OPS = Object.freeze({
  clipboardRead: 'op_os_clipboard_read',
  clipboardWrite: 'op_os_clipboard_write',
  open: 'op_os_open',
  notify: 'op_os_notify',
})

export async function readText() {
  return core.op(OPS.clipboardRead)
}

export async function writeText(text) {
  return core.op(OPS.clipboardWrite, `${text}`)
}

export async function open(target) {
  return core.op(OPS.open, `${target}`)
}

/**
 * Send a desktop notification.
 *
 * Uses `org.freedesktop.portal.Notification`, falling back to
 * `org.freedesktop.Notifications`. Fire-and-forget: a resolved promise only
 * means the notification was handed off, not that it was displayed.
 *
 * @param {{ title?: string, body?: string }} [message]
 * @returns {Promise<void>}
 */
export async function notify({ title = '', body = '' } = {}) {
  return core.op(OPS.notify, `${title}`, `${body}`)
}
