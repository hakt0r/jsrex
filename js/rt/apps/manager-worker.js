import { stat, writeFile } from '../io.js'
import { effect } from '../signals.js'
import { TERMINATED, Worker } from '../workers.js'

const READY_TIMEOUT = 10_000

const noop = () => {}
const not_a_file = () => false

const is_file = (path) => stat(path).then((info) => info.is_file === true).catch(not_a_file)


export const stop = (state, entry) => {
  entry.stop?.()
  return entry.worker.shutdown().catch(noop).then(() => state.channels.delete(entry.channel))
}

export const await_ready = (record, worker) =>
  new Promise((resolve, reject) => {
    let settled = false
    let timer = null
    let stop = null
    const finish = (failure, message = null) => {
      if (settled) return
      settled = true
      stop?.()
      if (timer !== null) clearTimeout(timer)
      if (failure instanceof Error) reject(failure)
      else resolve(message)
    }
    const on_ready = (message) => finish(null, message)
    const on_terminated = () => finish(readiness_failure(record.host, 'terminated before becoming ready'))
    const on_timeout = () => finish(readiness_failure(record.host, 'did not become ready'))
    const check = () => {
      const failure = startup_error(worker.messages.value)
      if (failure !== null) return finish(startup_failure(record.host, failure))
      if (worker.state.value === TERMINATED) return on_terminated()
      const message = worker.messages.value.find((candidate) => is_ready(candidate, record))
      if (message !== undefined) return on_ready(message)
    }
    timer = setTimeout(on_timeout, READY_TIMEOUT)
    stop = effect(check)
    if (settled) stop()
  })

const is_ready = (message, record) =>
  message?.ready === true && message.dir === record.dir && message.host === record.host

const startup_error = (messages) =>
  messages.find((message) => typeof message?.__jsrexStartupError === 'string')?.__jsrexStartupError ??
  null

const startup_failure = (host, message) => {
  const error = new Error(`rt:apps: worker for ${host} failed to start: ${message}`)
  error.status = 502
  return error
}

const readiness_failure = (host, reason) => {
  const error = new Error(`rt:apps: worker for ${host} ${reason}`)
  error.status = 502
  return error
}

export const watch_state = (entry) => {
  let reported = false
  entry.stop = effect(() => {
    if (entry.worker.state.value !== TERMINATED || reported) return
    reported = true
    console.error(`rt:apps: worker for ${entry.host} terminated`)
  })
}

export const start_worker = async (record, channel) => {
  const path = harness_path(record.dir)
  await writeFile(path, harness_source(record, channel))
  const import_map = await bundle_import_map(record.dir)
  return new Worker(path, { name: `app:${record.host}`, importMap: import_map })
}

const bundle_import_map = async (dir) => {
  const path = `${dir === '/' ? '' : dir}/importmap.json`
  return (await is_file(path)) ? path : null
}

const harness_path = (dir) => `${dir === '/' ? '' : dir}/__jsrex_app.js`

const harness_source = (record, channel) => {
  const module_entry = /\.[cm]?js$/.test(record.entry)
  const app = module_entry
    ? `import * as app from ${JSON.stringify(`./${record.entry}`)}`
    : 'const app = {}'
  return [
    "import { runApp } from 'rt:apps'",
    app,
    `runApp(app, ${JSON.stringify({ channel, dir: record.dir, host: record.host })})`,
    '',
  ].join('\n')
}
