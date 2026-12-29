import decodeQR from 'qr/decode.js'
import { useEffect, useRef } from 'react'
import { createPortal } from 'react-dom'
import { t } from '../panel/lib/i18n.ts'
import { Button, store, toast } from '../panel/ui/core.tsx'
import { phone } from './phone.ts'

/** Whoever waits for a code, while the camera is on */
const waiting = store<((text: string | null) => void) | null>(null)
/** Reads one QR code with the camera. Nothing if the person gave up. */
export function scanCode(): Promise<string | null> {
  stopScan()
  return new Promise((done) =>
    waiting.set((text) => {
      waiting.set(null)
      done(text)
    }),
  )
}
export function stopScan() {
  const w = waiting.get()
  w?.(null)
  return !!w
}
export function Scanner() {
  return waiting.use() && createPortal(<View />, document.body)
}
/** Focus and zoom are missing in the types of TypeScript. */
type Lens = MediaTrackCapabilities & { focusMode?: string[]; zoom?: { min: number; max: number } }
const open = (which: MediaTrackConstraints) =>
  navigator.mediaDevices.getUserMedia({
    video: { ...which, width: { ideal: 1920 }, height: { ideal: 1080 } },
  })
/**
 * The main camera on the back. Phones with several lenses sometimes offer another one first, which cannot focus on
 * something near. Android numbers them, and 0 is the main one.
 */
async function camera() {
  const first = await open({ facingMode: 'environment' })
  const all = await navigator.mediaDevices.enumerateDevices().catch(() => [])
  const main = all.find((x) => x.kind === 'videoinput' && /\b0, facing back/.test(x.label))
  const track = first.getVideoTracks()[0]
  if (!main || !track || track.label === main.label) return first
  // Most phones open only one camera at a time.
  track.stop()
  return open({ deviceId: { exact: main.deviceId } }).catch(() => open({ facingMode: 'environment' }))
}
/**
 * Sharp all the time, and a little closer: held further away, a phone focuses much faster. Both always go together,
 * because what is not named goes back to how it was.
 */
async function adjust(track: MediaStreamTrack, mode: 'continuous' | 'single-shot' = 'continuous') {
  const can: Lens = track.getCapabilities?.() ?? {}
  const want: Record<string, unknown> = {}
  if (can.zoom && can.zoom.max > can.zoom.min) want.zoom = Math.min(can.zoom.max, Math.max(can.zoom.min, 1.6))
  if (can.focusMode?.includes(mode)) want.focusMode = mode
  if (mode === 'single-shot') want.pointsOfInterest = [{ x: 0.5, y: 0.5 }]
  if (Object.keys(want).length)
    await track.applyConstraints({ advanced: [want as MediaTrackConstraintSet] }).catch(() => {})
}
/** Looks for a sharp picture again, after a tap */
async function focus(track?: MediaStreamTrack) {
  const can: Lens = track?.getCapabilities?.() ?? {}
  if (!track || !can.focusMode?.includes('single-shot')) return
  await adjust(track, 'single-shot')
  setTimeout(() => track.readyState === 'live' && void adjust(track), 2000)
}
/**
 * What to look at, in turns: how much larger than the frame, and the most pixels. A smaller picture hides noise and
 * the pixels of a screen, a larger one shows a dense code. The last one finds a code that is larger than the frame.
 */
const looks = [
  [1.3, 960],
  [1.3, 480],
  [9, 960],
] as const
/**
 * The part of the picture inside of the frame on the screen, with some room around it, in all the detail that the
 * camera has. The rest of the picture is cut off by the screen and would only make the code smaller.
 */
function look(
  v: HTMLVideoElement,
  frame: Element,
  c: CanvasRenderingContext2D,
  [room, max]: readonly [number, number],
) {
  const { videoWidth: w, videoHeight: h } = v
  const a = v.getBoundingClientRect()
  const b = frame.getBoundingClientRect()
  const scale = Math.max(a.width / w, a.height / h)
  const side = Math.floor(Math.min((b.width * room) / scale, w, h))
  const size = Math.min(side, max)
  if (!(size > 0)) return null
  const at = (middle: number, length: number) => Math.max(0, Math.min(length - side, middle - side / 2))
  const x = at(w / 2 + (b.x + b.width / 2 - a.x - a.width / 2) / scale, w)
  const y = at(h / 2 + (b.y + b.height / 2 - a.y - a.height / 2) / scale, h)
  c.canvas.width = c.canvas.height = size
  c.drawImage(v, x, y, side, side, 0, 0, size, size)
  try {
    return decodeQR(c.getImageData(0, 0, size, size))
  } catch {
    // No code in this picture
    return null
  }
}
function View() {
  const video = useRef<HTMLVideoElement>(null)
  const frame = useRef<HTMLDivElement>(null)
  const track = useRef<MediaStreamTrack>(undefined)
  useEffect(() => {
    let stream: MediaStream | undefined
    let timer = 0
    let gone = false
    const work = async () => {
      try {
        stream = await camera()
      } catch (e) {
        if (gone) return
        const no = (e as Error).name === 'NotAllowedError'
        toast(no ? t('The app needs the camera to scan a code.') : t('The camera does not start.'), {
          bad: true,
          action: no
            ? { label: t('Settings'), run: () => void phone('settings').catch(() => {}) }
            : undefined,
        })
        return stopScan()
      }
      const v = video.current
      if (gone || !v) return stream.getTracks().forEach((x) => x.stop())
      v.srcObject = stream
      await v.play().catch(() => {})
      track.current = stream.getVideoTracks()[0]
      if (track.current) void adjust(track.current)
      const c = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!
      let turn = 0
      const next = () => {
        const text = frame.current && look(v, frame.current, c, looks[turn++ % looks.length]!)
        if (text) {
          navigator.vibrate?.(40)
          return waiting.get()?.(text)
        }
        timer = window.setTimeout(next, 60)
      }
      if (!gone) next()
    }
    void work()
    return () => {
      gone = true
      clearTimeout(timer)
      stream?.getTracks().forEach((x) => x.stop())
    }
  }, [])
  return (
    <div className="fixed inset-0 z-60 flex flex-col items-center justify-end gap-6 bg-bg p-6">
      <video
        ref={video}
        muted
        playsInline
        className="absolute inset-0 size-full object-cover"
        onPointerDown={() => void focus(track.current)}
      />
      <div
        ref={frame}
        className="pointer-events-none relative my-auto aspect-square w-full max-w-72 rounded-2xl border-4 border-info"
      />
      <p className="relative rounded-md bg-panel px-4 py-2">
        {t('Point the camera at the code on the other device.')}
      </p>
      <Button className="relative" onClick={stopScan}>
        {t('Cancel')}
      </Button>
    </div>
  )
}
