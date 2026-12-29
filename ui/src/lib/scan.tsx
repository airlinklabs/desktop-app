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
/** A square from the middle of the picture, which is where the frame on the screen is */
function look(v: HTMLVideoElement, c: CanvasRenderingContext2D) {
  const side = Math.min(v.videoWidth, v.videoHeight)
  const size = Math.min(side, 800)
  if (!size) return null
  c.canvas.width = c.canvas.height = size
  c.drawImage(v, (v.videoWidth - side) / 2, (v.videoHeight - side) / 2, side, side, 0, 0, size, size)
  try {
    return decodeQR(c.getImageData(0, 0, size, size))
  } catch {
    // No code in this picture
    return null
  }
}
function View() {
  const video = useRef<HTMLVideoElement>(null)
  useEffect(() => {
    let stream: MediaStream | undefined
    let timer = 0
    let gone = false
    const work = async () => {
      try {
        stream = await navigator.mediaDevices.getUserMedia({
          video: { facingMode: 'environment', width: { ideal: 1280 }, height: { ideal: 1280 } },
        })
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
      const c = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!
      const next = () => {
        const text = look(v, c)
        if (text) {
          navigator.vibrate?.(40)
          return waiting.get()?.(text)
        }
        timer = window.setTimeout(next, 120)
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
      <video ref={video} muted playsInline className="absolute inset-0 size-full object-cover" />
      <div className="relative my-auto aspect-square w-full max-w-72 rounded-2xl border-4 border-info" />
      <p className="relative rounded-md bg-panel px-4 py-2">
        {t('Point the camera at the code on the other device.')}
      </p>
      <Button className="relative" onClick={stopScan}>
        {t('Cancel')}
      </Button>
    </div>
  )
}
