import { store } from '../panel/ui/core.tsx'
import type { Place, Target } from './ipc.ts'

/** A tab holds several panes. Each one can stand on any side of any other. */
export type Content =
  | { type: 'term'; target: Exclude<Target, { kind: 'console' | 'screen' }>; run?: string }
  | { type: 'console'; panel: string; id: string }
  | { type: 'screen'; panel: string; vm: string }
  | { type: 'files'; place: Place; path: string }
  | { type: 'editor'; place: Place; path: string }
export interface Pane {
  id: string
  title: string
  content: Content
}
/** One pane, or two parts with a divider between them. */
export type Node = string | { id: string; axis: 'x' | 'y'; at: number; a: Node; b: Node }
export type Side = 'left' | 'right' | 'top' | 'bottom'
export interface Tab {
  id: string
  root: Node
  active: string
}
export interface Tabs {
  /** `null` is the start page. */
  current: string | null
  tabs: Tab[]
  panes: Record<string, Pane>
}
export const MAX = 8
let n = 0
const id = () => `p${++n}`
export const tabs = store<Tabs>({ current: null, tabs: [], panes: {} })

// Pure steps, so they can be tested without a window.
export const leaves = (x: Node): string[] => (typeof x === 'string' ? [x] : [...leaves(x.a), ...leaves(x.b)])
const map = (x: Node, f: (pane: string) => Node | null): Node | null => {
  if (typeof x === 'string') return f(x)
  const [a, b] = [map(x.a, f), map(x.b, f)]
  return a && b ? { ...x, a, b } : (a ?? b)
}
const beside = (old: Node, add: Node, side: Side): Node => ({
  id: id(),
  axis: side === 'left' || side === 'right' ? 'x' : 'y',
  at: 50,
  ...(side === 'left' || side === 'top' ? { a: add, b: old } : { a: old, b: add }),
})
export interface Rect {
  left: number
  top: number
  width: number
  height: number
}
/** Where the panes and the dividers between them are, in percent. A divider knows the area that it divides. */
export function layout(root: Node) {
  const panes: Record<string, Rect> = {}
  const bars: { id: string; axis: 'x' | 'y'; at: number; area: Rect }[] = []
  const walk = (x: Node, r: Rect) => {
    if (typeof x === 'string') {
      panes[x] = r
      return
    }
    bars.push({ id: x.id, axis: x.axis, at: x.at, area: r })
    if (x.axis === 'x') {
      const w = (r.width * x.at) / 100
      walk(x.a, { ...r, width: w })
      walk(x.b, { ...r, left: r.left + w, width: r.width - w })
    } else {
      const h = (r.height * x.at) / 100
      walk(x.a, { ...r, height: h })
      walk(x.b, { ...r, top: r.top + h, height: r.height - h })
    }
  }
  walk(root, { left: 0, top: 0, width: 100, height: 100 })
  return { panes, bars }
}
const drop = (s: Tabs, pane: string): Tabs => {
  const at = s.tabs.findIndex((t) => leaves(t.root).includes(pane))
  if (at < 0) return s
  const t = s.tabs[at]!
  const all = leaves(t.root)
  const root = map(t.root, (p) => (p === pane ? null : p))
  if (root) {
    const active =
      t.active === pane ? all.filter((p) => p !== pane)[Math.max(0, all.indexOf(pane) - 1)]! : t.active
    return { ...s, tabs: s.tabs.with(at, { ...t, root, active }) }
  }
  const rest = s.tabs.toSpliced(at, 1)
  const current = s.current === t.id ? ((rest[at] ?? rest[at - 1])?.id ?? null) : s.current
  return { ...s, tabs: rest, current }
}
/** Puts something on one side of a pane. */
const dock = (s: Tabs, add: Node, target: string, side: Side): Tabs => {
  const at = s.tabs.findIndex((t) => leaves(t.root).includes(target))
  const t = s.tabs[at]
  if (!t || leaves(t.root).length + leaves(add).length > MAX) return s
  const root = map(t.root, (p) => (p === target ? beside(p, add, side) : p))!
  return { ...s, current: t.id, tabs: s.tabs.with(at, { ...t, root, active: leaves(add)[0]! }) }
}
export const steps = {
  open(s: Tabs, p: Pane, tab: string): Tabs {
    const t: Tab = { id: tab, root: p.id, active: p.id }
    return { current: tab, tabs: [...s.tabs, t], panes: { ...s.panes, [p.id]: p } }
  },
  /** Next to a pane. Without a side, where there is more room. */
  split(s: Tabs, p: Pane, target: string, side?: Side): Tabs {
    const t = s.tabs.find((x) => leaves(x.root).includes(target))
    if (!t) return s
    const r = layout(t.root).panes[target]!
    const next = dock(s, p.id, target, side ?? (r.width >= r.height ? 'right' : 'bottom'))
    return next === s ? s : { ...next, panes: { ...s.panes, [p.id]: p } }
  },
  close(s: Tabs, pane: string): Tabs {
    const { [pane]: _, ...panes } = s.panes
    return { ...drop(s, pane), panes }
  },
  /** An open pane, or a whole tab, to the side of a pane. It keeps running. */
  dock(s: Tabs, what: { pane: string } | { tab: string }, target: string, side: Side): Tabs {
    if ('pane' in what) {
      if (what.pane === target) return s
      const without = drop(s, what.pane)
      const next = dock(without, what.pane, target, side)
      return next === without ? s : next
    }
    const from = s.tabs.find((t) => t.id === what.tab)
    if (!from || leaves(from.root).includes(target)) return s
    const next = dock(s, from.root, target, side)
    if (next === s) return s
    const tabs = next.tabs
      .filter((t) => t !== from)
      .map((t) => (t.id === next.current ? { ...t, active: from.active } : t))
    return { ...next, tabs }
  },
  swap(s: Tabs, a: string, b: string): Tabs {
    const change = (p: string) => (p === a ? b : p === b ? a : p)
    const tabs = s.tabs.map((t) => {
      const all = leaves(t.root)
      if (!all.includes(a) && !all.includes(b)) return t
      return { ...t, root: map(t.root, change)!, active: all.includes(b) ? a : change(t.active) }
    })
    return { ...s, tabs }
  },
  /** Into a tab of its own. */
  alone(s: Tabs, pane: string, tab: string): Tabs {
    const p = s.panes[pane]
    const from = s.tabs.find((t) => leaves(t.root).includes(pane))
    return !p || !from || from.root === pane ? s : steps.open(drop(s, pane), p, tab)
  },
  size(s: Tabs, bar: string, at: number): Tabs {
    const walk = (x: Node): Node =>
      typeof x === 'string' ? x : { ...x, at: x.id === bar ? at : x.at, a: walk(x.a), b: walk(x.b) }
    return { ...s, tabs: s.tabs.map((t) => (t.id === s.current ? { ...t, root: walk(t.root) } : t)) }
  },
  order(s: Tabs, tab: string, before: string | null): Tabs {
    const t = s.tabs.find((x) => x.id === tab)
    if (!t || tab === before) return s
    const rest = s.tabs.filter((x) => x !== t)
    const at = before ? rest.findIndex((x) => x.id === before) : rest.length
    return { ...s, tabs: rest.toSpliced(at < 0 ? rest.length : at, 0, t) }
  },
}

// ── What the interface calls ────────────────────────────────────────────
/** Asked before a pane closes, for example because of unsaved text. */
export const guards = new Map<string, () => Promise<boolean>>()
/** How the places at the left change what a file manager shows. */
export const leading = new Map<string, (place: Place, path: string) => void>()
const set = (f: (s: Tabs) => Tabs) => tabs.set(f(tabs.get()))
/** Next to the active pane, or next to a certain one. */
export type Beside = boolean | { pane: string; side: Side }
export const currentTab = () => {
  const s = tabs.get()
  return s.tabs.find((x) => x.id === s.current)
}
export function open(content: Content, title: string, where: Beside = false) {
  const p = { id: id(), title, content }
  const target = where === true ? currentTab()?.active : where ? where.pane : undefined
  set((s) => {
    const next = target ? steps.split(s, p, target, typeof where === 'object' ? where.side : undefined) : s
    // A full tab takes no more.
    return next === s ? steps.open(s, p, id()) : next
  })
  return p.id
}
/** Goes to an open pane with the same content instead of opening it twice. */
export function openOnce(content: Content, title: string, where: Beside = false) {
  const same = Object.values(tabs.get().panes).find(
    (p) => JSON.stringify(p.content) === JSON.stringify(content),
  )
  if (!same) return void open(content, title, where)
  if (typeof where === 'object') dockAt({ pane: same.id }, where.pane, where.side)
  focus(same.id)
}
export function focus(pane: string) {
  const s = tabs.get()
  const at = s.tabs.findIndex((t) => leaves(t.root).includes(pane))
  if (at < 0) return
  const t = s.tabs[at]!
  if (s.current === t.id && t.active === pane) return
  tabs.set({ ...s, current: t.id, tabs: s.tabs.with(at, { ...t, active: pane }) })
}
export async function close(pane: string) {
  if (!(await (guards.get(pane)?.() ?? true))) return false
  set((s) => steps.close(s, pane))
  return true
}
export async function closeTab(tab: string) {
  const t = tabs.get().tabs.find((x) => x.id === tab)
  for (const p of t ? leaves(t.root) : []) if (!(await close(p))) return
}
export const show = (tab: string | null) => set((s) => ({ ...s, current: tab }))
export const dockAt = (what: { pane: string } | { tab: string }, target: string, side: Side) =>
  set((s) => steps.dock(s, what, target, side))
export const swap = (a: string, b: string) => set((s) => steps.swap(s, a, b))
export const alone = (pane: string) => set((s) => steps.alone(s, pane, id()))
export const resize = (bar: string, at: number) => set((s) => steps.size(s, bar, at))
export const reorder = (tab: string, before: string | null) => set((s) => steps.order(s, tab, before))
export const patchPane = (pane: string, p: Partial<Omit<Pane, 'id'>>) =>
  set((s) => (s.panes[pane] ? { ...s, panes: { ...s.panes, [pane]: { ...s.panes[pane], ...p } } } : s))
export function step(by: number) {
  const s = tabs.get()
  const all = [null, ...s.tabs.map((t) => t.id)]
  show(all[(all.indexOf(s.current) + by + all.length) % all.length]!)
}
