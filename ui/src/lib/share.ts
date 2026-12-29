import { SerializeAddon } from '@xterm/addon-serialize'
import type { Terminal } from '@xterm/xterm'
import { t } from '../panel/lib/i18n.ts'
import { store, toast } from '../panel/ui/core.tsx'
import { call, onCore } from './ipc.ts'

/**
 * Terminals that somebody else sees. The guest gets a picture of the terminal and then everything that is written to
 * it. Whether the guest may type is decided in the core, see `core/src/share.rs`.
 */
export interface Share {
  id: string
  code: string
  /** Nobody came yet, somebody is here, or left again */
  state: 'waiting' | 'here' | 'left'
  name: string
  write: boolean
}
export const shares = store<Record<string, Share>>({})
/** The pane whose code is shown */
export const showing = store<string | null>(null)

interface Source {
  term: Terminal
  type: (text: string) => void
  /** What was written while the picture is being taken */
  late: string[] | null
  decoder: TextDecoder
}
const sources = new Map<string, Source>()
const put = (pane: string, s: Partial<Share>) => {
  const old = shares.get()[pane]
  if (old) shares.set({ ...shares.get(), [pane]: { ...old, ...s } })
}
const tell = (pane: string, data: string, fresh = false) => {
  const s = shares.get()[pane]
  if (s) void call('share_data', { id: s.id, data, fresh }).catch(() => {})
}
/** Makes a terminal shareable. `line` is for consoles, which take whole commands and echo nothing. */
export function attach(pane: string, term: Terminal, type: (text: string) => void, line = false) {
  const s: Source = {
    term,
    type: line ? lines(pane, type) : type,
    late: null,
    decoder: new TextDecoder(),
  }
  sources.set(pane, s)
  const out = (data: string) => {
    if (shares.get()[pane]?.state !== 'here') return
    if (s.late) s.late.push(data)
    else tell(pane, data)
  }
  const write = term.write.bind(term)
  term.write = (data, done) => {
    if (shares.get()[pane]?.state === 'here')
      out(typeof data === 'string' ? data : s.decoder.decode(data, { stream: true }))
    write(data, done)
  }
  const reset = term.reset.bind(term)
  term.reset = () => {
    out('\x1bc')
    reset()
  }
  const size = term.onResize(({ cols, rows }) => {
    const x = shares.get()[pane]
    if (x) void call('share_size', { id: x.id, cols, rows }).catch(() => {})
  })
  return () => {
    size.dispose()
    sources.delete(pane)
    if (shares.get()[pane]) void stop(pane)
  }
}
function lines(pane: string, run: (text: string) => void) {
  let text = ''
  return (data: string) => {
    for (const c of data)
      if (c === '\r') {
        tell(pane, '\r\x1b[2K')
        if (text) run(`${text}\r`)
        text = ''
      } else if (c === '\x7f') {
        if (text) tell(pane, '\b \b')
        text = text.slice(0, -1)
      } else if (c >= ' ') {
        text += c
        tell(pane, c)
      }
  }
}
export async function start(pane: string) {
  const s = sources.get(pane)
  if (!s) return
  if (!shares.get()[pane]) {
    const { cols, rows } = s.term
    const r = await call<{ id: string; code: string }>('share_open', { cols, rows })
    shares.set({ ...shares.get(), [pane]: { ...r, state: 'waiting', name: '', write: false } })
  }
  showing.set(pane)
}
export async function stop(pane: string) {
  const { [pane]: s, ...rest } = shares.get()
  shares.set(rest)
  if (showing.get() === pane) showing.set(null)
  if (s) await call('share_stop', { id: s.id })
}
export async function setWrite(pane: string, write: boolean) {
  const s = shares.get()[pane]
  if (!s) return
  await call('share_write', { id: s.id, on: write })
  put(pane, { write })
}
export const canShare = (pane: string) => sources.has(pane)

/** The whole picture first, then what came while it was taken. */
function picture(pane: string) {
  const s = sources.get(pane)
  if (!s) return
  s.late = []
  s.term.write('', () => {
    const a = new SerializeAddon()
    s.term.loadAddon(a)
    const all = a.serialize({ scrollback: 500 })
    a.dispose()
    tell(pane, `\x1bc${all}${(s.late ?? []).join('')}`, true)
    s.late = null
  })
}
export function listenShares() {
  void onCore((e) => {
    if (e.type !== 'guest' && e.type !== 'guestInput') return
    const pane = Object.entries(shares.get()).find(([, s]) => s.id === e.data.share)?.[0]
    if (!pane) return
    if (e.type === 'guestInput') return sources.get(pane)?.type(e.data.data)
    if (e.data.state === 'joined') {
      if (showing.get() === pane) showing.set(null)
      put(pane, { state: 'here', name: e.data.name, write: e.data.write })
      picture(pane)
    } else {
      put(pane, { state: 'left' })
      toast(t('{name} no longer sees your terminal', { name: e.data.name }))
    }
  })
}
