const ENTITIES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }
const DEFAULT_ENGINE = 'podman'

const escape = (value) => String(value ?? '').replace(/[&<>"']/g, (char) => ENTITIES[char])
const login_command = (engine, user, host) => `${engine} login --username ${user} --password-stdin ${host}`

const STYLE = `
:root { color-scheme: dark; }
* { box-sizing: border-box; }
body {
  margin: 0; min-height: 100vh; display: grid; place-items: center; padding: 32px;
  background: radial-gradient(1200px 600px at 50% -10%, #132036 0%, #070b14 55%, #05070c 100%);
  color: #e6edf7; font: 16px/1.55 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;
}
main {
  width: min(520px, 100%); padding: 40px 36px 30px; border-radius: 22px;
  background: linear-gradient(180deg, rgba(19,32,54,.92), rgba(9,14,24,.94));
  border: 1px solid rgba(103,232,249,.16);
  box-shadow: 0 30px 80px -30px rgba(0,0,0,.9), 0 0 0 1px rgba(255,255,255,.02) inset;
}
.mark { display: flex; align-items: center; gap: 10px; margin-bottom: 26px; }
.mark svg { width: 30px; height: 30px; }
.mark b { font-size: 15px; letter-spacing: .14em; text-transform: uppercase; color: #8aa0b8; font-weight: 600; }
.check { width: 64px; height: 64px; margin-bottom: 22px; }
.check circle { fill: rgba(52,211,153,.12); stroke: rgba(52,211,153,.5); stroke-width: 2; }
.check path { fill: none; stroke: #34d399; stroke-width: 5; stroke-linecap: round; stroke-linejoin: round;
  stroke-dasharray: 40; stroke-dashoffset: 40; animation: draw .45s .15s ease-out forwards; }
@keyframes draw { to { stroke-dashoffset: 0; } }
h1 { margin: 0 0 8px; font-size: 25px; letter-spacing: -.02em; }
.lead { margin: 0 0 24px; color: #9db0c6; }
.lead strong { color: #e6edf7; font-weight: 600; }
code, .cmd {
  font-family: ui-monospace, "JetBrains Mono", "SFMono-Regular", Menlo, monospace; font-size: 13px;
}
.cmd {
  display: block; padding: 13px 15px; border-radius: 12px; color: #cfe9f2;
  background: rgba(3,8,15,.72); border: 1px solid rgba(103,232,249,.14); overflow-wrap: anywhere;
}
.cmd::before { content: "$ "; color: #67e8f9; }
.note { margin: 18px 0 0; color: #7d90a6; font-size: 14px; }
.foot { display: flex; align-items: center; justify-content: space-between; gap: 16px; margin-top: 28px;
  padding-top: 20px; border-top: 1px solid rgba(255,255,255,.06); color: #6f8299; font-size: 13px; }
button {
  appearance: none; border: 1px solid rgba(103,232,249,.35); background: rgba(103,232,249,.1);
  color: #c9f6ff; font: inherit; font-weight: 600; padding: 9px 18px; border-radius: 999px; cursor: pointer;
}
button:hover { background: rgba(103,232,249,.18); }
`

const CHECK = `<svg class="check" viewBox="0 0 64 64" aria-hidden="true">
  <circle cx="32" cy="32" r="30" />
  <path d="M19 33.5l9 9 17-19" />
</svg>`

const MARK = `<div class="mark">
  <svg viewBox="0 0 32 32" aria-hidden="true"><rect width="32" height="32" rx="9" fill="#0b1220"/>
  <circle cx="16" cy="16" r="6" fill="none" stroke="#67e8f9" stroke-width="2"/>
  <path d="M16 4v6M16 22v6M4 16h6M22 16h6" stroke="#67e8f9" stroke-width="2" stroke-linecap="round"/></svg>
  <b>jsrex</b>
</div>`

export const authorized_page = ({ host, user, engine = DEFAULT_ENGINE, printed = false }) => {
  const name = escape(user) || 'you'
  const target = escape(host)
  const command = escape(login_command(engine, name, target))
  const outcome = printed
    ? 'The token is printed in your terminal.'
    : `Your terminal is running <code>${escape(engine)} login</code> now.`
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark"><meta name="robots" content="noindex,nofollow">
<title>authorized · ${target}</title><style>${STYLE}</style></head>
<body><main>
  ${MARK}
  ${CHECK}
  <h1>You're signed in</h1>
  <p class="lead"><strong>${name}</strong> is authorized for <strong>${target}</strong>.</p>
  <span class="cmd">${command}</span>
  <p class="note">${outcome}</p>
  <div class="foot"><span>You can close this tab.</span><button onclick="window.close()">Close</button></div>
</main></body></html>`
}
