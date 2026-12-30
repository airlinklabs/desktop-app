import { WebglAddon } from '@xterm/addon-webgl'
import type { Terminal } from '@xterm/xterm'

/** All terminals that are drawn this way right now. They share one picture of the letters. */
const fast = new Set<Terminal>()
/** After the letters changed. Clearing the shared picture for one alone leaves the others with wrong letters. */
export function redrawLetters() {
  for (const x of fast) x.clearTextureAtlas()
}
/**
 * Draws with the graphics card where that works. The web view of Linux shows such a picture only with the next one,
 * so the last line would be missing until something else changes.
 *
 * Browsers allow only a few such pictures and drop the oldest, so a terminal that is not visible gives its own back.
 * Returns how to tell whether it is visible.
 */
export function drawFast(x: Terminal): (visible: boolean) => void {
  if (/Linux/.test(navigator.platform)) return () => {}
  let stop: (() => void) | null = null
  const start = () => {
    const gl = new WebglAddon()
    const end = () => {
      if (stop !== end) return
      stop = null
      fast.delete(x)
      const own = [...(x.element?.querySelectorAll<HTMLCanvasElement>('.xterm-screen canvas') ?? [])]
      gl.dispose()
      for (const c of own) c.getContext('webgl2')?.getExtension('WEBGL_lose_context')?.loseContext()
      x.refresh(0, x.rows - 1)
    }
    stop = end
    gl.onContextLoss(end)
    try {
      x.loadAddon(gl)
      fast.add(x)
    } catch {
      // The slower way of drawing works everywhere.
      end()
    }
  }
  x.loadAddon({
    activate() {},
    dispose() {
      stop = null
      fast.delete(x)
    },
  })
  return (visible) => {
    if (!visible) stop?.()
    else if (!stop) start()
  }
}
