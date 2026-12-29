import { WebglAddon } from '@xterm/addon-webgl'
import type { Terminal } from '@xterm/xterm'

/**
 * Draws with the graphics card where that works. The web view of Linux shows such a picture only with the next one,
 * so the last line would be missing until something else changes.
 */
export function drawFast(x: Terminal) {
  if (/Linux/.test(navigator.platform)) return
  try {
    const gl = new WebglAddon()
    gl.onContextLoss(() => gl.dispose())
    x.loadAddon(gl)
  } catch {
    /* the slower way of drawing works everywhere */
  }
}
