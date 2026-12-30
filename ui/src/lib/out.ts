import { startDrag } from '@crabnebula/tauri-plugin-drag'
import icon from '../assets/file.png?inline'
import { toastError } from '../panel/ui/core.tsx'

/**
 * At the edge of the window a drag of the system takes over from the one of the page. `get` returns the files, or
 * nothing if there are none.
 */
export async function leave(
  el: HTMLElement,
  pointer: number,
  get: (held: () => boolean) => Promise<string[] | null>,
) {
  // The button is still down. Only its release outside of the page can end that.
  let held = true
  const up = () => {
    held = false
  }
  addEventListener('pointerup', up, { once: true })
  addEventListener('mouseup', up, { once: true })
  try {
    const item = await get(() => held)
    // Without a pressed button the system would drop them right where the pointer is.
    if (item?.length && held) await startDrag({ item, icon, mode: 'copy' })
  } catch (e) {
    toastError(e)
  }
  removeEventListener('pointerup', up)
  removeEventListener('mouseup', up)
  if (el.hasPointerCapture(pointer)) el.releasePointerCapture(pointer)
}
export const atEdge = (m: PointerEvent) =>
  m.clientX <= 0 || m.clientY <= 0 || m.clientX >= innerWidth - 1 || m.clientY >= innerHeight - 1
