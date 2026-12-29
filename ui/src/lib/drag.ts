import { startDrag } from '@crabnebula/tauri-plugin-drag'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { type PointerEvent as ReactPointer, useCallback, useRef } from 'react'
import icon from '../assets/file.png?inline'
import { t } from '../panel/lib/i18n.ts'
import { errorText, store, toast, toastError } from '../panel/ui/core.tsx'
import type { Load } from './dock.ts'
import * as dock from './dock.ts'
import { call, codeOf, type Place } from './ipc.ts'
import { base, parent, samePlace } from './path.ts'

/**
 * Dragging inside of the app runs on pointer events, because Windows gives a web view either dragging within
 * the page or files from other programs, not both. At the edge of the window a drag of the system takes over.
 */
export interface Cargo {
  place: Place
  paths: string[]
}
export interface Target {
  /** Where files would go. Nothing if they cannot go here. */
  into: () => { place: Place; dir: string } | null
  /** Instead of a copy, for example into a terminal. */
  drop?: (c: Cargo) => void
  /** The pointer rests here, for example on a tab that should come to the front. */
  rest?: () => void
}
const targets = new WeakMap<Element, { current: Target }>()
export function useDrop(target: Target) {
  const r = useRef(target)
  r.current = target
  return useCallback((el: Element | null) => {
    if (el) targets.set(el, r)
  }, [])
}

export const ghost = store<{ x: number; y: number; text: string; copy: boolean } | null>(null)
let over: Element | null = null
let resting: ReturnType<typeof setTimeout> | undefined
const paint = (el: Element | null) => {
  if (over === el) return
  over?.removeAttribute('data-over')
  el?.setAttribute('data-over', '')
  over = el
}
/** Whether files may go there: not into themselves, and not to where they already are. */
export function fits(c: Cargo, to: { place: Place; dir: string }) {
  if (!samePlace(c.place, to.place)) return true
  return c.paths.every((p) => p !== to.dir && !to.dir.startsWith(`${p}/`) && parent(p) !== to.dir)
}
function find(x: number, y: number, c: Cargo | null): { el: Element; target: Target } | null {
  for (let el = document.elementFromPoint(x, y); el; el = el.parentElement) {
    const target = targets.get(el)?.current
    if (!target) continue
    const to = target.into()
    if (target.drop || target.rest || (to && (!c || fits(c, to)))) return { el, target }
  }
  return null
}
let restingOn: Element | null = null
function hover(x: number, y: number, c: Cargo | null) {
  const hit = find(x, y, c)
  paint(hit && (hit.target.drop || hit.target.into()) ? hit.el : null)
  if (restingOn === (hit?.el ?? null)) return hit
  restingOn = hit?.el ?? null
  clearTimeout(resting)
  if (hit?.target.rest) resting = setTimeout(hit.target.rest, 600)
  return hit
}
function clear() {
  clearTimeout(resting)
  restingOn = null
  paint(null)
  ghost.set(null)
  document.body.classList.remove('dragging')
}

export async function copy(c: Cargo, to: { place: Place; dir: string }, cut: boolean) {
  try {
    await call('copy', { from: c.place, paths: c.paths, to: to.place, dir: to.dir, cut })
  } catch (e) {
    toastError(e)
  }
}
function drop(x: number, y: number, c: Cargo, cut: (to: Place) => boolean) {
  const hit = find(x, y, c)
  if (!hit) return
  if (hit.target.drop) return hit.target.drop(c)
  const to = hit.target.into()
  if (to) void copy(c, to, cut(to.place))
}

// ── Out of the window ───────────────────────────────────────────────────
/** Copies that already lie here, so a second try starts at once. */
const staged = new Map<string, { at: number; files: string[] }>()
async function leave(c: Cargo, held: () => boolean) {
  const key = JSON.stringify(c)
  let s = staged.get(key)
  if (!s || Date.now() - s.at > 5 * 60_000) {
    if (c.place.kind !== 'local') toast(t('Getting the files. Keep holding, or drag them again in a moment.'))
    try {
      s = { at: Date.now(), files: await call<string[]>('stage', { place: c.place, paths: c.paths }) }
    } catch (e) {
      if (codeOf(e) !== 'cancelled') toast(errorText(e), { bad: true })
      return
    }
    if (c.place.kind !== 'local') staged.set(key, s)
  }
  // Without a pressed button the system would drop them right where the pointer is.
  if (!held()) return void toast(t('The files are ready. Drag them again.'))
  await startDrag({ item: s.files, icon, mode: 'copy' }).catch(toastError)
}

/** Begins to drag after a few pixels, so clicks stay clicks. */
export function begin(e: ReactPointer, cargo: () => Cargo) {
  if (e.button !== 0 || e.pointerType === 'touch') return
  const [sx, sy, id] = [e.clientX, e.clientY, e.pointerId]
  const el = e.currentTarget as HTMLElement
  let c: Cargo | null = null
  let held = true
  const [ctrl, shift] = navigator.platform.startsWith('Mac')
    ? (['altKey', 'metaKey'] as const)
    : (['ctrlKey', 'shiftKey'] as const)
  /** Like the file manager of the system: within one place files move, to another they are copied. */
  const cut = (m: PointerEvent | KeyboardEvent, to: Place) =>
    m[shift] || (!m[ctrl] && samePlace(c!.place, to))
  const move = (m: PointerEvent) => {
    if (m.pointerId !== id) return
    if (!c) {
      if (Math.hypot(m.clientX - sx, m.clientY - sy) < 6) return
      c = cargo()
      if (!c.paths.length) return end()
      document.body.classList.add('dragging')
      el.setPointerCapture(id)
    }
    const { clientX: x, clientY: y } = m
    if (x <= 0 || y <= 0 || x >= innerWidth - 1 || y >= innerHeight - 1) {
      const out = c
      detach()
      clear()
      // The button is still down. Only its release outside of the page can end that.
      const up = () => {
        held = false
      }
      addEventListener('pointerup', up, { once: true })
      addEventListener('mouseup', up, { once: true })
      void leave(out, () => held).finally(() => {
        removeEventListener('pointerup', up)
        removeEventListener('mouseup', up)
        if (el.hasPointerCapture(id)) el.releasePointerCapture(id)
      })
      return
    }
    const hit = hover(x, y, c)
    const to = hit?.target.into()
    const text =
      c.paths.length === 1
        ? base(c.paths[0]!)
        : t('{n, plural, one {# item} other {# items}}', { n: c.paths.length })
    ghost.set({ x, y, text, copy: !!to && !hit?.target.drop && !cut(m, to.place) })
  }
  const up = (m: PointerEvent) => {
    if (m.pointerId !== id) return
    const done = c
    end()
    if (!done) return
    // The click that follows would change the selection.
    addEventListener('click', (k) => k.stopPropagation(), { capture: true, once: true })
    setTimeout(() => drop(m.clientX, m.clientY, done, (to) => cut(m, to)))
  }
  const key = (k: KeyboardEvent) => {
    if (k.key === 'Escape' && c) {
      k.stopPropagation()
      end()
    }
  }
  const detach = () => {
    removeEventListener('pointermove', move)
    removeEventListener('pointerup', up)
    removeEventListener('pointercancel', end)
    removeEventListener('keydown', key, true)
  }
  const end = () => {
    detach()
    clear()
  }
  addEventListener('pointermove', move)
  addEventListener('pointerup', up)
  addEventListener('pointercancel', end)
  addEventListener('keydown', key, true)
}

/** Files from other programs, and links of the panel from the browser. */
interface Arrival {
  type: 'enter' | 'over' | 'drop' | 'leave'
  paths?: string[]
  link?: string | null
  position?: { x: number; y: number }
}
type Held = { cargo: Cargo } | { load: Load } | null
export function receive(open: (link: string) => Promise<Held>) {
  let held: Promise<Held> = Promise.resolve(null)
  let now: Held = null
  const take = async (p: Arrival): Promise<Held> => {
    const paths = p.paths ?? []
    // macOS tells nothing about links, so the pasteboard has to be asked.
    const link = p.link ?? (paths.length ? null : await call<string | null>('dragged'))
    if (link) return open(link)
    if (!paths.length) return null
    return {
      cargo: { place: { kind: 'local' }, paths: await call<string[]>('slashes', { paths }) },
    }
  }
  const on = async (p: Arrival) => {
    if (p.type === 'leave') {
      now = null
      held = Promise.resolve(null)
      dock.clear()
      return clear()
    }
    const [x, y] = [p.position!.x / devicePixelRatio, p.position!.y / devicePixelRatio]
    if (p.type === 'enter') {
      now = null
      held = take(p).catch(() => null)
      const mine = held
      const got = await mine
      if (held === mine) now = got
      return
    }
    if (p.type === 'over') {
      if (now && 'load' in now) dock.hover(now.load, x, y)
      else if (now) hover(x, y, now.cargo)
      return
    }
    const got = await held
    now = null
    held = Promise.resolve(null)
    dock.clear()
    clear()
    if (!got) return
    if ('load' in got) dock.release(got.load, x, y)
    else drop(x, y, got.cargo, () => false)
  }
  // Some browsers offer a link also like a file. `dragged` tells about it as well, so here it is left out.
  let link = false
  void getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type === 'enter') link = payload.paths.some((x) => /^https?:/.test(x))
    if (!link) void on(payload as Arrival)
  })
  // See `drop/src/lib.rs`
  void listen<Arrival>('dragged', (e) => void on(e.payload))
}

// ── Copy and paste ──────────────────────────────────────────────────────
export const clipboard = store<(Cargo & { cut: boolean }) | null>(null)
export async function paste(to: { place: Place; dir: string }) {
  const c = clipboard.get()
  if (!c) return
  if (c.cut) clipboard.set(null)
  if (c.cut && samePlace(c.place, to.place) && c.paths.every((p) => parent(p) === to.dir)) return
  await copy(c, to, c.cut)
}
