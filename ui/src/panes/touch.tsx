import type { Terminal } from '@xterm/xterm'
import { ClipboardPaste, Ellipsis, Keyboard } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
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
/** What the shell has to get so that its line reads like `next` where it read like `prev` before. */
export function retype(prev: string, next: string) {
  const [a, b] = [[...prev], [...next]]
  let same = 0
  while (same < a.length && a[same] === b[same]) same++
  return '\x7f'.repeat(a.length - same) + b.slice(same).join('').replace(/\r?\n/g, '\r')
}
/**
 * Typing with the keyboard of a phone. It writes whole words into the field, and changes them afterwards: while it
 * suggests, corrects or swipes. xterm.js waits for the end of a word and then sends some of it twice. Here each
 * change of the field goes to the shell at once, so the letters and the cursor are where the person types.
 */
export function keyboard(el: HTMLElement, x: Terminal) {
  const field = x.textarea!
  let sent = ''
  const clear = () => {
    field.value = sent = ''
  }
  field.autocapitalize = 'none'
  field.spellcheck = false
  field.setAttribute('autocorrect', 'off')
  field.setAttribute('autocomplete', 'off')
  const input = (e: Event) => {
    e.stopPropagation()
    const data = retype(sent, field.value)
    sent = field.value
    if (data) x.input(data)
    if (data.includes('\r')) clear()
  }
  const down = (e: KeyboardEvent) => {
    const text = e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey
    // What changes the field arrives as `input`.
    if (e.isComposing || e.keyCode === 229 || text || (e.key === 'Backspace' && field.value))
      return e.stopPropagation()
    // xterm.js sends all other keys, and with them the line of the field is over.
    if (!['Shift', 'Control', 'Alt', 'Meta', 'Backspace', 'Unidentified'].includes(e.key)) clear()
  }
  const hush = (e: Event) => e.stopPropagation()
  el.addEventListener('input', input, true)
  el.addEventListener('keydown', down, true)
  for (const n of ['keypress', 'compositionstart', 'compositionupdate', 'compositionend'])
    el.addEventListener(n, hush, true)
  field.addEventListener('blur', clear)
  return clear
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
  const again = useRef(0)
  const stop = () => clearTimeout(again.current)
  useEffect(() => stop, [])
  const m = mods.current
  const arrow = (c: string) => () => type(`\x1b${term()?.modes.applicationCursorKeysMode ? 'O' : '['}${c}`)
  const key = (
    label: ReactNode,
    run: () => void,
    { name, on, holds }: { name?: string; on?: boolean; holds?: boolean } = {},
  ) => (
    <button
      key={name ?? String(label)}
      type="button"
      aria-label={name}
      aria-pressed={on}
      onPointerDown={(e) => {
        // The focus stays in the terminal, so the keyboard stays open.
        e.preventDefault()
        if (!holds) return
        const more = () => {
          run()
          again.current = window.setTimeout(more, 60)
        }
        stop()
        again.current = window.setTimeout(more, 400)
      }}
      onPointerUp={stop}
      onPointerLeave={stop}
      onPointerCancel={stop}
      onContextMenu={(e) => e.preventDefault()}
      onClick={run}
      className={clsx(
        'grid h-10 min-w-0 select-none place-items-center whitespace-nowrap rounded-md font-mono text-[13px] active:bg-raise [&>svg]:size-4',
        on && 'bg-info/25 text-info',
      )}
    >
      {label}
    </button>
  )
  const go = (c: string, label: string, name: string) => key(label, arrow(c), { name, holds: true })
  return (
    <div role="toolbar" aria-label={t('More keys')} className="flex-none border-t bg-side p-1">
      <div className="grid grid-cols-9 gap-0.5">
        {key('Esc', () => type('\x1b'))}
        {key('Tab', () => type('\t'))}
        {key('Ctrl', () => mods.set({ ...m, ctrl: !m.ctrl }), { on: m.ctrl })}
        {key('Alt', () => mods.set({ ...m, alt: !m.alt }), { on: m.alt })}
        {go('D', '←', t('Left'))}
        {go('B', '↓', t('Down'))}
        {go('A', '↑', t('Up'))}
        {go('C', '→', t('Right'))}
        {key(<Ellipsis />, () => setAll(!all), { name: t('More keys'), on: all })}
      </div>
      {all && (
        <div className="mt-0.5 grid grid-cols-6 gap-0.5">
          {['|', '/', '-', '~'].map((c) => key(c, () => type(c)))}
          {key(<ClipboardPaste />, paste, { name: t('Paste') })}
          {key(<Keyboard />, () => term()?.blur(), { name: t('Hide keyboard') })}
          {key(t('Home'), () => type('\x1b[H'), { name: t('Start of the line') })}
          {key(t('End'), () => type('\x1b[F'), { name: t('End of the line') })}
          {key('PgUp', () => type('\x1b[5~'), { name: t('Page up'), holds: true })}
          {key('PgDn', () => type('\x1b[6~'), { name: t('Page down'), holds: true })}
          {key('^C', () => type('\x03'), { name: 'Ctrl+C' })}
          {key('^D', () => type('\x04'), { name: 'Ctrl+D' })}
        </div>
      )}
    </div>
  )
}
/** The part of a line around a column that somebody most likely means: a word, a path or an address. */
export function wordAt(line: string, at: number): [number, number] {
  const part = (i: number) => /[^\s"'`()[\]{}<>|;,]/.test(line[i] ?? ' ')
  let [from, to] = [at, at]
  if (!part(at)) return [at, 1]
  while (from > 0 && part(from - 1)) from--
  while (part(to + 1)) to++
  return [from, to - from + 1]
}
/**
 * Fingers on a terminal: one scrolls through what was, or inside of a program that fills the screen, and moves a
 * terminal that is wider than the phone. Two make the text larger or smaller. Holding one down selects a word.
 */
export function fingers(
  el: HTMLElement,
  x: Terminal,
  type: (data: string) => void,
  zoom: { size: () => number; set: (n: number) => void; moved: () => void },
) {
  let at = { x: 0, y: 0, time: 0 }
  let speed = 0
  let rest = 0
  let id = -1
  let two = 0
  let start = 0
  let frame = 0
  const apart = (e: TouchEvent) =>
    Math.hypot(e.touches[0]!.clientX - e.touches[1]!.clientX, e.touches[0]!.clientY - e.touches[1]!.clientY)
  const scroll = (by: number) => {
    const before = el.scrollTop
    el.scrollTop += by
    const line = (el.querySelector('.xterm-screen')?.clientHeight ?? 400) / x.rows
    rest += by - (el.scrollTop - before)
    const n = Math.trunc(rest / line)
    if (!n) return
    rest -= n * line
    if (x.buffer.active.type === 'normal') x.scrollLines(n)
    else type(`\x1b${x.modes.applicationCursorKeysMode ? 'O' : '['}${n > 0 ? 'B' : 'A'}`.repeat(Math.abs(n)))
  }
  const down = (e: TouchEvent) => {
    cancelAnimationFrame(frame)
    const f = e.touches[0]!
    if (e.touches.length === 2) {
      two = apart(e)
      start = zoom.size()
    }
    id = f.identifier
    at = { x: f.clientX, y: f.clientY, time: e.timeStamp }
    speed = rest = 0
  }
  const move = (e: TouchEvent) => {
    e.preventDefault()
    e.stopPropagation()
    if (e.touches.length === 2 && two) return zoom.set(Math.round((start * apart(e)) / two))
    const f = [...e.touches].find((y) => y.identifier === id)
    if (!f || two) return
    const [dx, dy] = [at.x - f.clientX, at.y - f.clientY]
    speed = 0.7 * (dy / Math.max(1, e.timeStamp - at.time)) + 0.3 * speed
    at = { x: f.clientX, y: f.clientY, time: e.timeStamp }
    if (dx || dy) zoom.moved()
    el.scrollLeft += dx
    scroll(dy)
  }
  const up = (e: TouchEvent) => {
    if (e.touches.length) return
    // Goes on for a moment, like every other list on a phone. A program would get too many keys.
    if (!two && e.timeStamp - at.time < 60 && Math.abs(speed) > 0.3 && x.buffer.active.type === 'normal') {
      let last = performance.now()
      const glide = (now: number) => {
        scroll(speed * (now - last))
        speed *= 0.996 ** (now - last)
        last = now
        if (Math.abs(speed) > 0.03) frame = requestAnimationFrame(glide)
      }
      frame = requestAnimationFrame(glide)
    }
    two = 0
  }
  const hold = (e: MouseEvent) => {
    const screen = el.querySelector('.xterm-screen')?.getBoundingClientRect()
    if (!screen || x.hasSelection()) return
    const col = Math.floor(((e.clientX - screen.left) / screen.width) * x.cols)
    const row = x.buffer.active.viewportY + Math.floor(((e.clientY - screen.top) / screen.height) * x.rows)
    const line = x.buffer.active.getLine(row)?.translateToString() ?? ''
    const [from, length] = wordAt(line, Math.max(0, col))
    if (line.slice(from, from + length).trim()) x.select(from, row, length)
  }
  el.addEventListener('touchstart', down, { passive: true, capture: true })
  el.addEventListener('touchmove', move, { passive: false, capture: true })
  el.addEventListener('touchend', up, { passive: true, capture: true })
  el.addEventListener('touchcancel', up, { passive: true, capture: true })
  el.addEventListener('contextmenu', hold, { capture: true })
  return () => cancelAnimationFrame(frame)
}
