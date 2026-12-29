import { store } from '../panel/ui/core.tsx'
import type { Place, Target } from './ipc.ts'

/** A tab holds up to four panes next to each other. Any pane may stand next to any other. */
export type Content =
  | { type: 'term'; target: Exclude<Target, { kind: 'console' }>; run?: string }
  | { type: 'console'; panel: string; id: string }
  | { type: 'files'; place: Place; path: string }
  | { type: 'editor'; place: Place; path: string }
export interface Pane {
  id: string
  title: string
  content: Content
}
export interface Tab {
  id: string
  panes: string[]
  active: string
  /** Where the dividers are, in percent. */
  x: number
  y: number
}
export interface Tabs {
  /** `null` is the start page. */
  current: string | null
  tabs: Tab[]
  panes: Record<string, Pane>
}
export const MAX = 4
let n = 0
const id = () => `p${++n}`
export const tabs = store<Tabs>({ current: null, tabs: [], panes: {} })

// Pure steps, so they can be tested without a window.
const drop = (s: Tabs, pane: string): Tabs => {
  const at = s.tabs.findIndex((t) => t.panes.includes(pane))
  if (at < 0) return s
  const t = s.tabs[at]!
  const panes = t.panes.filter((p) => p !== pane)
  if (panes.length) {
    const next = {
      ...t,
      panes,
      active: t.active === pane ? panes[Math.max(0, t.panes.indexOf(pane) - 1)]! : t.active,
    }
    return { ...s, tabs: s.tabs.with(at, next) }
  }
  const rest = s.tabs.toSpliced(at, 1)
  const current = s.current === t.id ? ((rest[at] ?? rest[at - 1])?.id ?? null) : s.current
  return { ...s, tabs: rest, current }
}
export const steps = {
  open(s: Tabs, p: Pane, tab: string): Tabs {
    const t: Tab = { id: tab, panes: [p.id], active: p.id, x: 50, y: 50 }
    return { current: tab, tabs: [...s.tabs, t], panes: { ...s.panes, [p.id]: p } }
  },
  split(s: Tabs, p: Pane, tab: string): Tabs {
    const at = s.tabs.findIndex((t) => t.id === tab)
    const t = s.tabs[at]
    if (!t || t.panes.length >= MAX) return s
    const panes = t.panes.toSpliced(t.panes.indexOf(t.active) + 1, 0, p.id)
    return {
      current: tab,
      tabs: s.tabs.with(at, { ...t, panes, active: p.id }),
      panes: { ...s.panes, [p.id]: p },
    }
  },
  close(s: Tabs, pane: string): Tabs {
    const { [pane]: _, ...panes } = s.panes
    return { ...drop(s, pane), panes }
  },
  /** Into another tab, or into one of its own. The pane itself keeps running. */
  move(s: Tabs, pane: string, to: string | null, tab: string): Tabs {
    const p = s.panes[pane]
    const from = s.tabs.find((t) => t.panes.includes(pane))
    if (!p || !from || from.id === to) return s
    if (to === null) return from.panes.length < 2 ? s : steps.open(drop(s, pane), p, tab)
    if ((s.tabs.find((t) => t.id === to)?.panes.length ?? MAX) >= MAX) return s
    return steps.split(drop(s, pane), p, to)
  },
  merge(s: Tabs, from: string, to: string): Tabs {
    const a = s.tabs.find((t) => t.id === from)
    const b = s.tabs.find((t) => t.id === to)
    if (!a || !b || a === b || a.panes.length + b.panes.length > MAX) return s
    return a.panes.reduce((x, p) => steps.move(x, p, to, ''), s)
  },
  order(s: Tabs, tab: string, before: string | null): Tabs {
    const t = s.tabs.find((x) => x.id === tab)
    if (!t || tab === before) return s
    const rest = s.tabs.filter((x) => x !== t)
    const at = before ? rest.findIndex((x) => x.id === before) : rest.length
    return { ...s, tabs: rest.toSpliced(at < 0 ? rest.length : at, 0, t) }
  },
}
/** Position of each pane in percent: one, two columns, one above two, or a square. */
export function rects(t: Tab): { left: number; top: number; width: number; height: number }[] {
  const { x, y } = t
  const r = (left: number, top: number, width: number, height: number) => ({ left, top, width, height })
  if (t.panes.length === 1) return [r(0, 0, 100, 100)]
  if (t.panes.length === 2) return [r(0, 0, x, 100), r(x, 0, 100 - x, 100)]
  if (t.panes.length === 3) return [r(0, 0, x, 100), r(x, 0, 100 - x, y), r(x, y, 100 - x, 100 - y)]
  return [r(0, 0, x, y), r(x, 0, 100 - x, y), r(0, y, x, 100 - y), r(x, y, 100 - x, 100 - y)]
}

// ── What the interface calls ────────────────────────────────────────────
/** Asked before a pane closes, for example because of unsaved text. */
export const guards = new Map<string, () => Promise<boolean>>()
const set = (f: (s: Tabs) => Tabs) => tabs.set(f(tabs.get()))
export function open(content: Content, title: string, beside = false) {
  const p = { id: id(), title, content }
  const s = tabs.get()
  const t = s.tabs.find((x) => x.id === s.current)
  set((s) => (beside && t && t.panes.length < MAX ? steps.split(s, p, t.id) : steps.open(s, p, id())))
  return p.id
}
/** Goes to an open pane with the same content instead of opening it twice. */
export function openOnce(content: Content, title: string, beside = false) {
  const same = Object.values(tabs.get().panes).find(
    (p) => JSON.stringify(p.content) === JSON.stringify(content),
  )
  if (same) focus(same.id)
  else open(content, title, beside)
}
export function focus(pane: string) {
  const s = tabs.get()
  const at = s.tabs.findIndex((t) => t.panes.includes(pane))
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
  for (const p of tabs.get().tabs.find((t) => t.id === tab)?.panes ?? []) if (!(await close(p))) return
}
export const show = (tab: string | null) => set((s) => ({ ...s, current: tab }))
export const move = (pane: string, to: string | null) => set((s) => steps.move(s, pane, to, id()))
export const merge = (from: string, to: string) => set((s) => steps.merge(s, from, to))
export const reorder = (tab: string, before: string | null) => set((s) => steps.order(s, tab, before))
export const patchTab = (tab: string, p: Partial<Pick<Tab, 'x' | 'y'>>) =>
  set((s) => ({ ...s, tabs: s.tabs.map((t) => (t.id === tab ? { ...t, ...p } : t)) }))
export const patchPane = (pane: string, p: Partial<Omit<Pane, 'id'>>) =>
  set((s) => (s.panes[pane] ? { ...s, panes: { ...s.panes, [pane]: { ...s.panes[pane], ...p } } } : s))
export function step(by: number) {
  const s = tabs.get()
  const all = [null, ...s.tabs.map((t) => t.id)]
  show(all[(all.indexOf(s.current) + by + all.length) % all.length]!)
}
