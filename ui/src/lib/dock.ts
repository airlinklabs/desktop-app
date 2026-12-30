import type { ReactNode, PointerEvent as ReactPointer } from 'react'
import { store } from '../panel/ui/core.tsx'
import { atEdge, leave } from './out.ts'
import {
  alone,
  type Beside,
  currentTab,
  dockAt,
  layout,
  leaves,
  MAX,
  type Side,
  show,
  swap,
  tabs,
} from './tabs.ts'

/**
 * Arranging by dragging: something is carried over the window, and every pane shows where it would go. Files have
 * their own way in `drag.ts`, because they are copied and not opened.
 */
export interface Way {
  label: string
  icon: ReactNode
  run: (where: Beside) => unknown
}
export interface Load {
  title: string
  /** An open pane or tab, which only moves */
  pane?: string
  tab?: string
  /** Something that can be opened. With several ways, the person chooses after the drop. */
  ways?: Way[]
  /** Which host, server or machine it is */
  key?: string
  /** Files that stand for it outside of the window, for example shortcuts on the desktop */
  out?: () => Promise<string[]>
  /** Can be dropped everywhere */
  any?: () => void
}
export type Hit =
  | { at: 'side'; pane: string; side: Side }
  | { at: 'swap'; pane: string }
  | { at: 'strip' }
  | { at: 'thing'; key: string }
  | { at: 'any' }
export const carried = store<{ x: number; y: number; title: string; hit: Hit | null } | null>(null)
export interface Choice {
  x: number
  y: number
  title: string
  ways: { label: string; icon: ReactNode; run: () => unknown }[]
}
export const choice = store<Choice | null>(null)

/** The nearest edge of an area. */
export function sideOf(
  r: { left: number; top: number; width: number; height: number },
  x: number,
  y: number,
) {
  const [dx, dy] = [(x - r.left) / r.width, (y - r.top) / r.height]
  const near: [Side, number][] = [
    ['left', dx],
    ['right', 1 - dx],
    ['top', dy],
    ['bottom', 1 - dy],
  ]
  const side = near.reduce((a, b) => (b[1] < a[1] ? b : a))[0]
  return { side, middle: Math.abs(dx - 0.5) < 0.17 && Math.abs(dy - 0.5) < 0.17 }
}
function find(l: Load, x: number, y: number): { hit: Hit; el: Element } | null {
  const el = document.elementFromPoint(x, y)
  if (!el) return null
  if (l.any) return { hit: { at: 'any' }, el }
  const pane = el.closest<HTMLElement>('[data-pane]')
  if (pane) {
    const id = pane.dataset.pane!
    const here = currentTab()
    const inside = here ? leaves(here.root) : []
    if (l.pane === id || (l.tab && l.tab === here?.id)) return null
    const { side, middle } = sideOf(pane.getBoundingClientRect(), x, y)
    if (l.pane && middle) return { hit: { at: 'swap', pane: id }, el: pane }
    const from = l.tab && tabs.get().tabs.find((t) => t.id === l.tab)
    const more = l.pane ? (inside.includes(l.pane) ? 0 : 1) : from ? leaves(from.root).length : 1
    return inside.length + more > MAX ? null : { hit: { at: 'side', pane: id, side }, el: pane }
  }
  const strip = el.closest('[data-strip]')
  if (strip && !l.tab) {
    const single = l.pane && tabs.get().tabs.some((t) => t.root === l.pane)
    return single ? null : { hit: { at: 'strip' }, el: strip }
  }
  const other = el.closest<HTMLElement>('[data-thing]')
  if (other && l.ways && l.key && other.dataset.thing !== l.key)
    return { hit: { at: 'thing', key: other.dataset.thing! }, el: other }
  return null
}
let painted: Element | null = null
const paint = (el: Element | null) => {
  if (painted === el) return
  painted?.removeAttribute('data-over')
  el?.setAttribute('data-over', '')
  painted = el
}
let resting: ReturnType<typeof setTimeout> | undefined
let restingOn: string | undefined
/** Shows what a drop would do here. */
export function hover(l: Load, x: number, y: number) {
  const f = find(l, x, y)
  paint(f && (f.hit.at === 'thing' || f.hit.at === 'strip') ? f.el : null)
  carried.set({ x, y, title: l.title, hit: f?.hit ?? null })
  document.body.classList.add('dragging')
  // Resting on a tab brings it to the front, so its panes can take what is carried.
  const tab = document.elementFromPoint(x, y)?.closest<HTMLElement>('[data-tab]')?.dataset.tab
  if (tab === restingOn) return
  restingOn = tab
  clearTimeout(resting)
  if (tab && tab !== l.tab) resting = setTimeout(() => show(tab), 350)
}
export function clear() {
  clearTimeout(resting)
  restingOn = undefined
  paint(null)
  carried.set(null)
  document.body.classList.remove('dragging')
}
type Partner = (key: string) => { name: string; ways: Way[] } | null
let partner: Partner = () => null
/** Where the other thing comes from when one is dropped on another. */
export const setPartner = (f: Partner) => {
  partner = f
}
export function release(l: Load, x: number, y: number) {
  const hit = find(l, x, y)?.hit
  clear()
  if (!hit) return
  if (hit.at === 'any') return l.any!()
  const pick = (where: Beside, before?: (way: number) => unknown) => {
    const ways = l.ways!.map((w, i) => ({
      ...w,
      run: async () => {
        await before?.(i)
        await w.run(where)
      },
    }))
    if (ways.length === 1) return void ways[0]!.run()
    choice.set({ x, y, title: l.title, ways })
  }
  if (hit.at === 'swap') return swap(l.pane!, hit.pane)
  if (hit.at === 'strip') return l.pane ? alone(l.pane) : pick(false)
  if (hit.at === 'thing') {
    const p = partner(hit.key)
    return p ? pick(true, (i) => p.ways[i]?.run(false)) : undefined
  }
  if (l.pane) return dockAt({ pane: l.pane }, hit.pane, hit.side)
  if (l.tab) return dockAt({ tab: l.tab }, hit.pane, hit.side)
  pick({ pane: hit.pane, side: hit.side })
}
/** Where a drop would put it, in percent of the window. */
export function preview(hit: Hit | null) {
  const tab = currentTab()
  if (!tab || !hit || (hit.at !== 'side' && hit.at !== 'swap')) return null
  const r = layout(tab.root).panes[hit.pane]
  if (!r || hit.at === 'swap') return r ?? null
  const [w, h] = [r.width / 2, r.height / 2]
  if (hit.side === 'left') return { ...r, width: w }
  if (hit.side === 'right') return { ...r, width: w, left: r.left + w }
  if (hit.side === 'top') return { ...r, height: h }
  return { ...r, height: h, top: r.top + h }
}

/** Begins after a few pixels, so clicks stay clicks. `along` may take over, for example to sort tabs. */
export function carry(e: ReactPointer, load: () => Load | null, along?: (x: number, y: number) => boolean) {
  if (e.button !== 0 || e.pointerType === 'touch') return
  const [sx, sy, id] = [e.clientX, e.clientY, e.pointerId]
  const el = e.currentTarget as HTMLElement
  let l: Load | null = null
  const move = (m: PointerEvent) => {
    if (m.pointerId !== id) return
    if (!l) {
      if (Math.hypot(m.clientX - sx, m.clientY - sy) < 6) return
      l = load()
      if (!l) return end()
      if (l.out) el.setPointerCapture(id)
    }
    const { out } = l
    if (out && atEdge(m)) {
      end()
      return void leave(el, id, out)
    }
    if (along?.(m.clientX, m.clientY)) {
      paint(null)
      document.body.classList.add('dragging')
      carried.set({ x: m.clientX, y: m.clientY, title: l.title, hit: null })
    } else hover(l, m.clientX, m.clientY)
  }
  const up = (m: PointerEvent) => {
    if (m.pointerId !== id) return
    const done = l
    end()
    if (!done) return
    // A click may follow, but not always, so it is only caught until the next turn.
    const stop = (k: Event) => k.stopPropagation()
    addEventListener('click', stop, { capture: true })
    setTimeout(() => {
      removeEventListener('click', stop, { capture: true })
      if (!along?.(m.clientX, m.clientY)) release(done, m.clientX, m.clientY)
    })
  }
  const key = (k: KeyboardEvent) => {
    if (k.key === 'Escape' && l) {
      k.stopPropagation()
      end()
    }
  }
  const end = () => {
    removeEventListener('pointermove', move)
    removeEventListener('pointerup', up)
    removeEventListener('pointercancel', end)
    removeEventListener('keydown', key, true)
    clear()
  }
  addEventListener('pointermove', move)
  addEventListener('pointerup', up)
  addEventListener('pointercancel', end)
  addEventListener('keydown', key, true)
}
