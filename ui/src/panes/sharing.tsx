import { Users } from 'lucide-react'
import { setWrite, shares, showing, stop } from '../lib/share.ts'
import { t } from '../panel/lib/i18n.ts'
import { Button, Toggle, toastError } from '../panel/ui/core.tsx'

/** Always visible above a shared terminal, so nobody forgets it. */
export function Sharing({ pane }: { pane: string }) {
  const s = shares.use()[pane]
  if (!s) return null
  return (
    <div
      role="status"
      className="flex flex-none flex-wrap items-center gap-x-4 gap-y-2 border-b border-info bg-info/15 px-3 py-1.5 text-sm"
    >
      <Users aria-hidden className="size-4 flex-none text-info" />
      <span className="min-w-0 flex-1 truncate">
        {s.state === 'here'
          ? t('{name} sees this terminal', { name: s.name })
          : s.state === 'left'
            ? t('{name} is away and can come back', { name: s.name })
            : t('Shared, waiting for your guest')}
      </span>
      {s.state === 'here' && (
        <Toggle
          label={t('May type')}
          checked={s.write}
          onChange={(on) => void setWrite(pane, on).catch(toastError)}
        />
      )}
      {s.state === 'waiting' && (
        <Button size="sm" onClick={() => showing.set(pane)}>
          {t('Show code')}
        </Button>
      )}
      <Button size="sm" variant="danger" onClick={() => void stop(pane).catch(toastError)}>
        {t('Stop sharing')}
      </Button>
    </div>
  )
}
