import { encode } from 'uqr'
import { t } from '../panel/lib/i18n.ts'

/** Larger ones are hard to read for the camera of a phone. */
export const fits = (text: string) => text.length <= 900
/** Always dark on light, because many cameras cannot read the opposite. */
export function Qr({ text }: { text: string }) {
  const { data, size } = encode(text, { ecc: 'L', border: 0 })
  const d = data.map((row, y) => row.map((on, x) => (on ? `M${x} ${y}h1v1h-1z` : '')).join('')).join('')
  return (
    <div data-theme="light" className="mx-auto w-full max-w-72 rounded-lg bg-panel p-4 text-ink">
      <svg
        viewBox={`0 0 ${size} ${size}`}
        shapeRendering="crispEdges"
        role="img"
        aria-label={t('QR code')}
        className="w-full"
      >
        <path d={d} fill="currentColor" />
      </svg>
    </div>
  )
}
