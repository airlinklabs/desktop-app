import { type RefObject, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { isPhone } from './phone.ts'

/**
 * Selecting by dragging a frame, like on a desktop. It begins on empty space, scrolls at the edges and takes every
 * `[data-thing]` that it touches. With Ctrl or Shift it adds to what was selected before.
 */
export function Frame({
  area,
  selected,
  select,
}: {
  area: RefObject<HTMLElement | null>
  selected: ReadonlySet<string>
  select: (keys: ReadonlySet<string>) => void
}) {
  const [shape, setShape] = useState<{ left: number; top: number; width: number; height: number } | null>(
    null,
  )
  const now = useRef({ selected, select })
  now.current = { selected, select }
  useEffect(() => {
    const page = area.current?.closest<HTMLElement>('[data-scroll]')
    if (!page || isPhone) return
    let stop = () => {}
    const down = (e: PointerEvent) => {
      const on = e.target as Element
      if (e.button !== 0 || e.pointerType === 'touch') return
      if (on.closest('[data-thing], [data-bar], button, a, input, textarea, select, label')) return
      const view = page.getBoundingClientRect()
      // The scrollbar
      if (e.clientX >= view.left + page.clientWidth) return
      stop()
      const more = e.ctrlKey || e.metaKey || e.shiftKey
      const before = more ? now.current.selected : new Set<string>()
      if (!more && now.current.selected.size) now.current.select(before)
      const [sx, sy] = [e.clientX, e.clientY + page.scrollTop]
      let [x, y] = [e.clientX, e.clientY]
      let running = false
      let frame = 0
      let last = ''
      const step = () => {
        frame = requestAnimationFrame(step)
        const over = Math.min(0, y - view.top - 30) + Math.max(0, y - view.bottom + 30)
        if (over) page.scrollTop += Math.max(-24, Math.min(24, over / 2))
        const [ax, ay] = [
          Math.max(view.left, Math.min(view.right, x)),
          Math.max(view.top, Math.min(view.bottom, y)),
        ]
        const start = sy - page.scrollTop
        const box = {
          left: Math.min(sx, ax),
          right: Math.max(sx, ax),
          top: Math.min(start, ay),
          bottom: Math.max(start, ay),
        }
        const top = Math.max(view.top, box.top)
        const bottom = Math.min(view.bottom, box.bottom)
        setShape({ left: box.left, top, width: box.right - box.left, height: bottom - top })
        const hit = [...page.querySelectorAll<HTMLElement>('[data-thing]')].filter((el) => {
          const r = el.getBoundingClientRect()
          return r.left < box.right && r.right > box.left && r.top < box.bottom && r.bottom > box.top
        })
        const keys = new Set([...before, ...hit.map((el) => el.dataset.thing!)])
        const id = [...keys].join()
        if (id !== last) now.current.select(keys)
        last = id
      }
      const move = (m: PointerEvent) => {
        if (m.pointerId !== e.pointerId) return
        ;[x, y] = [m.clientX, m.clientY]
        if (running || Math.hypot(x - e.clientX, y - e.clientY) < 5) return
        running = true
        page.setPointerCapture(e.pointerId)
        step()
      }
      const end = () => {
        cancelAnimationFrame(frame)
        removeEventListener('pointermove', move)
        removeEventListener('pointerup', end)
        removeEventListener('pointercancel', end)
        removeEventListener('keydown', key, true)
        setShape(null)
      }
      const key = (k: KeyboardEvent) => {
        if (k.key !== 'Escape' || !running) return
        k.stopPropagation()
        end()
        now.current.select(before)
      }
      stop = end
      addEventListener('pointermove', move)
      addEventListener('pointerup', end)
      addEventListener('pointercancel', end)
      addEventListener('keydown', key, true)
    }
    page.addEventListener('pointerdown', down)
    return () => {
      stop()
      page.removeEventListener('pointerdown', down)
    }
  }, [area])
  return shape && createPortal(<div aria-hidden className="frame" style={shape} />, document.body)
}
