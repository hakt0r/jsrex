// cursor-anim — per-target animated cursor frame cycling and timers.

const CURSOR_WIDTH = 24
const CURSOR_HEIGHT = 24
const the_error = (error) => error

export const create_animator = (helpers) => {
  const { pair_of, cursor_key, cursor_hooks, set_target_meta, snapshot_pixmaps, install_glyph, fallback_default } = helpers

  const clock_of = (state) => {
    if (state.cursorClock === undefined || state.cursorClock === null) {
      state.cursorClock = { setTimeout: (fn, ms) => setTimeout(fn, ms), clearTimeout: (id) => clearTimeout(id) }
    }
    return state.cursorClock
  }

  const animations_of = (state) => state.cursorAnimations ?? (state.cursorAnimations = new Map())
  const animation_key = (state, master) => pair_of(state, master) ?? state

  const clear_timer = (state, entry) => {
    if (entry.timer !== null && entry.timer !== undefined) clock_of(state).clearTimeout(entry.timer)
    entry.timer = null
    return null
  }

  const stop_animation = (state, master) => {
    const table = animations_of(state)
    const key = animation_key(state, master)
    const entry = table.get(key)
    if (entry === undefined) return null
    entry.cancelled = true
    clear_timer(state, entry)
    table.delete(key)
    return null
  }

  const cancel = (state, id) => {
    const table = animations_of(state)
    for (const [key, entry] of [...table]) {
      if (id !== undefined && entry.cursorId !== id) continue
      entry.cancelled = true
      clear_timer(state, entry)
      table.delete(key)
    }
    return null
  }

  const frame_pixels = (state, record) => {
    if (record.kind === 'glyph') return Promise.resolve(null)
    if (record.snapshot !== undefined) return Promise.resolve(record.snapshot).catch(the_error)
    if (record.pixels instanceof Uint8Array) return Promise.resolve(record.pixels)
    return snapshot_pixmaps(state, record)
  }

  const frame_copy = (state, record, pixels) => {
    const source = state.resources.get(record.source)
    const width = record.width ?? (source?.width > 0 ? source.width : CURSOR_WIDTH)
    const height = record.height ?? (source?.height > 0 ? source.height : CURSOR_HEIGHT)
    const copy = {
      ...record, type: 'cursor', width, height,
      hotspotX: record.hotspotX ?? record.x ?? 0,
      hotspotY: record.hotspotY ?? record.y ?? 0,
    }
    delete copy.snapshot
    if (pixels instanceof Uint8Array) copy.pixels = pixels
    return copy
  }

  const prepare_frame = (state, record, delay) => {
    const entry = { cursor: record.id, delay, record: null, ready: null, snapshot: null }
    entry.ready = Promise.resolve(frame_pixels(state, record)).then((pixels) => {
      entry.record = frame_copy(state, record, pixels)
      return entry.record
    }).catch(the_error)
    entry.snapshot = entry.ready
    return entry
  }

  const prepare = (state, records, frames) =>
    records.map((record, index) => prepare_frame(state, record, frames[index].delay))

  const attach = (state, cursor) => {
    cursor.snapshot = Promise.all(cursor.frames.map((frame) => frame.ready)).then(() => cursor)
    cursor.release = function release_anim() { return cancel(state, this.id) }
    return cursor
  }

  const frame_delay = (frame) => {
    const value = Number(frame?.delay ?? 0)
    return Number.isFinite(value) && value > 0 ? Math.floor(value) : 0
  }

  const total_delay = (frames) => frames.reduce((sum, frame) => sum + frame_delay(frame), 0)

  const schedule_anim = (state, entry) => {
    const frames = entry.record?.frames ?? []
    if (frames.length <= 1 || total_delay(frames) <= 0) return null
    const delay = Math.max(1, frame_delay(frames[entry.index]))
    entry.timer = clock_of(state).setTimeout(() => {
      entry.timer = null
      return tick_anim(state, entry)
    }, delay)
    return null
  }

  const frame_meta = (anim, frame, index) => {
    const meta = { ...frame, type: 'cursor', id: anim.id, sourceId: anim.id, version: `${anim.version ?? 0}:${index}` }
    delete meta.snapshot
    return meta
  }

  const apply_frame = (state, anim, frame, index, master) => {
    const meta = frame_meta(anim, frame, index)
    if (meta.kind === 'glyph') return install_glyph(state, meta, master)
    if (!(meta.pixels instanceof Uint8Array)) return fallback_default(state, meta, master)
    set_target_meta(state, meta, master)
    return Promise.resolve(cursor_hooks(state).cursor_from_pixmaps(state, meta, null, null, null,
      meta.hotspotX ?? meta.x ?? 0, meta.hotspotY ?? meta.y ?? 0, null, master,
      `${cursor_key(anim)}:${index}`)).catch(the_error)
  }

  const animation_active = (state, entry) =>
    entry.cancelled !== true && animations_of(state).get(animation_key(state, entry.master)) === entry

  const show_frame = (state, entry) => {
    const frame = entry.record.frames[entry.index]
    if (frame === undefined) return null
    return Promise.resolve(frame.ready).then(() => {
      if (!animation_active(state, entry)) return null
      return Promise.resolve(apply_frame(state, entry.record, frame.record ?? frame, entry.index, entry.master))
        .then((applied) => {
          if (animation_active(state, entry)) schedule_anim(state, entry)
          return applied
        })
    }).catch(the_error)
  }

  const tick_anim = (state, entry) => {
    if (!animation_active(state, entry)) return null
    if (state.cursorHidden === true) {
      schedule_anim(state, entry)
      return Promise.resolve(null)
    }
    const frames = entry.record.frames
    entry.index = (entry.index + 1) % frames.length
    return show_frame(state, entry)
  }

  const apply_anim_cursor = (state, cursor, force, master) => {
    const table = animations_of(state)
    const key = animation_key(state, master)
    const existing = table.get(key) ?? null
    if (!force && existing !== null && existing.cursorId === cursor.id) return null
    const version = cursor.version ?? 0
    const same = existing !== null && existing.cursorId === cursor.id && existing.version === version
    const index = same ? existing.index : 0
    stop_animation(state, master)
    const entry = { cursorId: cursor.id, record: cursor, version, master, index, timer: null, cancelled: false }
    table.set(key, entry)
    return show_frame(state, entry)
  }

  return { attach, prepare, apply_anim_cursor, stop_animation, cancel }
}
