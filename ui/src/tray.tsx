import { Check, CircleAlert, X } from 'lucide-react'
import { useState } from 'react'
import { placeName, transfers, tray } from './lib/core.ts'
import { call, failure, type Transfer } from './lib/ipc.ts'
import { base } from './lib/path.ts'
import { bytes, duration } from './panel/lib/format.ts'
import { t } from './panel/lib/i18n.ts'
import { Button, errorText, IconButton, Progress } from './panel/ui/core.tsx'

export const running = (v: Transfer) => ['scanning', 'asking', 'running'].includes(v.state)
export function Tray() {
  const open = tray.use()
  const list = transfers.use().filter((v) => !v.quiet)
  if (!open) return null
  return (
    <section
      aria-label={t('Transfers')}
      className="layer fixed end-3 bottom-3 z-30 flex max-h-[60vh] w-96 max-w-[calc(100vw-1.5rem)] flex-col rounded-xl border bg-panel shadow-float"
    >
      <header className="flex items-center gap-2 border-b ps-4 pe-2 py-1.5">
        <h2 className="flex-1">{t('Transfers')}</h2>
        {list.some((v) => !running(v)) && (
          <Button
            size="sm"
            variant="ghost"
            onClick={async () => {
              await call('transfers_clear')
              transfers.set(transfers.get().filter(running))
            }}
          >
            {t('Clear')}
          </Button>
        )}
        <IconButton
          size="sm"
          label={t('Close')}
          icon={<X className="size-4" />}
          onClick={() => tray.set(false)}
        />
      </header>
      {list.length ? (
        <ul className="rows overflow-y-auto">
          {list.toReversed().map((v) => (
            <Row key={v.id} v={v} />
          ))}
        </ul>
      ) : (
        <p className="px-4 py-8 text-center text-dim">{t('Nothing is being copied.')}</p>
      )}
    </section>
  )
}
function Row({ v }: { v: Transfer }) {
  const [more, setMore] = useState(false)
  const on = running(v)
  const left = v.speed > 0 ? (v.bytes - v.bytesDone) / v.speed : 0
  const name = v.more ? t('{name} and more', { name: v.label }) : v.label
  const state = {
    scanning: t('Looking through the files'),
    asking: t('Waiting for your answer'),
    running: `${bytes(v.bytesDone)} / ${bytes(v.bytes)} · ${bytes(v.speed)}/s${left > 2 ? ` · ${t('{time} left', { time: duration(left) })}` : ''}`,
    done: `${t('{n, plural, one {# file} other {# files}}', { n: v.filesDone })} · ${bytes(v.bytesDone)}`,
    failed: v.error ? errorText(failure(v.error)) : t('Failed'),
    cancelled: t('Cancelled'),
  }[v.state]
  return (
    <li className="grid gap-1.5 px-4 py-2.5">
      <div className="flex items-center gap-2">
        {v.state === 'done' && !v.problems.length && <Check className="size-4 flex-none text-ok" />}
        {(v.state === 'failed' || v.problems.length > 0) && (
          <CircleAlert className="size-4 flex-none text-bad" />
        )}
        <span className="min-w-0 flex-1 truncate">{name}</span>
        {on && (
          <IconButton
            size="sm"
            label={t('Cancel')}
            icon={<X className="size-4" />}
            onClick={() => call('transfer_cancel', { id: v.id })}
          />
        )}
      </div>
      {on && <Progress value={v.bytesDone} max={v.state === 'running' ? v.bytes : 0} label={name} />}
      <p className="truncate text-sm text-dim">{state}</p>
      <p className="truncate text-xs text-dim">
        {placeName(v.from)} → {placeName(v.to)} · {base(v.target)}
      </p>
      {v.skipped > 0 && <p className="text-xs text-dim">{t('{n} skipped', { n: v.skipped })}</p>}
      {v.problems.length > 0 && (
        <>
          <button type="button" className="link justify-self-start text-sm" onClick={() => setMore(!more)}>
            {t('{n, plural, one {# problem} other {# problems}}', { n: v.problems.length })}
          </button>
          {more && (
            <ul className="grid gap-1 text-sm">
              {v.problems.slice(0, 50).map((p) => (
                <li key={p.path}>
                  <span className="font-mono text-xs">{p.path}</span>
                  <span className="block text-dim">{errorText(failure(p.error))}</span>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </li>
  )
}
