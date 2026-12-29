import type { Terminal } from '@xterm/xterm'
import { ClipboardPaste, Keyboard } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { t } from '../panel/lib/i18n.ts'
import { clsx } from '../panel/ui/core.tsx'

/** What the next key is pressed together with */
export interface Mods {
  ctrl: boolean
  alt: boolean
}
/** Ctrl and Alt of the row below, applied to what the keyboard of the phone types. */
export function modded(data: string, m: Mods) {
  let d = data
  if (m.ctrl && d.length === 1) {
    const c = d.toUpperCase().charCodeAt(0)
    if (c >= 64 && c < 96) d = String.fromCharCode(c - 64)
    else if (d === ' ') d = '\0'
  }
  return m.alt ? `\x1b${d}` : d
}
/** Keys that the keyboard of a phone does not have. */
export function KeyRow({
  term,
  type,
  mods,
  paste,
}: {
  term: () => Terminal | null
  type: (data: string) => void
  mods: { current: Mods; set: (m: Mods) => void }
  paste: () => void
}) {
  const [all, setAll] = useState(false)
  const m = mods.current
  const arrow = (c: string) => () => type(`\x1b${term()?.modes.applicationCursorKeysMode ? 'O' : '['}${c}`)
  const key = (label: ReactNode, run: () => void, name?: string, on?: boolean) => (
    <button
      key={name ?? String(label)}
      type="button"
      aria-label={name}
      aria-pressed={on}
      // The focus stays in the terminal, so the keyboard stays open.
      onPointerDown={(e) => e.preventDefault()}
      onClick={run}
      className={clsx(
        'grid h-10 min-w-10 flex-1 place-items-center rounded-md px-2 font-mono text-sm active:bg-raise [&>svg]:size-4',
        on && 'bg-info/25 text-info',
      )}
    >
      {label}
    </button>
  )
  return (
    <div role="toolbar" aria-label={t('More keys')} className="flex-none border-t bg-side p-1">
      <div className="flex gap-0.5 overflow-x-auto [scrollbar-width:none]">
        {key('Esc', () => type('\x1b'))}
        {key('Tab', () => type('\t'))}
        {key('Ctrl', () => mods.set({ ...m, ctrl: !m.ctrl }), undefined, m.ctrl)}
        {key('←', arrow('D'), t('Left'))}
        {key('↓', arrow('B'), t('Down'))}
        {key('↑', arrow('A'), t('Up'))}
        {key('→', arrow('C'), t('Right'))}
        {key('⋯', () => setAll(!all), t('More keys'), all)}
      </div>
      {all && (
        <div className="flex gap-0.5 overflow-x-auto [scrollbar-width:none]">
          {key('Alt', () => mods.set({ ...m, alt: !m.alt }), undefined, m.alt)}
          {['|', '/', '-', '~'].map((c) => key(c, () => type(c)))}
          {key('Pos1', () => type('\x1b[H'), t('Start of the line'))}
          {key('End', () => type('\x1b[F'), t('End of the line'))}
          {key('PgUp', () => type('\x1b[5~'), t('Page up'))}
          {key('PgDn', () => type('\x1b[6~'), t('Page down'))}
          {key(<ClipboardPaste />, paste, t('Paste'))}
          {key(<Keyboard />, () => term()?.blur(), t('Hide keyboard'))}
        </div>
      )}
    </div>
  )
}
/** Scrolls with a finger: through what was, or inside of a program that fills the screen. */
export function fingers(el: HTMLElement, x: Terminal, type: (data: string) => void) {
  let last = 0
  let rest = 0
  let id = -1
  const down = (e: TouchEvent) => {
    if (e.touches.length !== 1) return
    id = e.touches[0]!.identifier
    last = e.touches[0]!.clientY
    rest = 0
  }
  const move = (e: TouchEvent) => {
    const now = [...e.touches].find((y) => y.identifier === id)
    if (!now) return
    e.preventDefault()
    e.stopPropagation()
    const line = (el.querySelector('.xterm-screen')?.clientHeight ?? 400) / x.rows
    rest += last - now.clientY
    last = now.clientY
    const n = Math.trunc(rest / line)
    if (!n) return
    rest -= n * line
    if (x.buffer.active.type === 'normal') x.scrollLines(n)
    else type(`\x1b${x.modes.applicationCursorKeysMode ? 'O' : '['}${n > 0 ? 'B' : 'A'}`.repeat(Math.abs(n)))
  }
  el.addEventListener('touchstart', down, { passive: true, capture: true })
  el.addEventListener('touchmove', move, { passive: false, capture: true })
}
