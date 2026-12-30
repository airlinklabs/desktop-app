import { Folder, Play, SquareTerminal } from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { here, overviews, saved } from './lib/core.ts'
import { files, localShell } from './lib/open.ts'
import { isPhone } from './lib/phone.ts'
import { tabs } from './lib/tabs.ts'
import { listThings, type Thing, ThingIcon } from './lib/things.tsx'
import { t } from './panel/lib/i18n.ts'
import { clsx, Dialog, Input, store } from './panel/ui/core.tsx'
import { typing } from './panes/term.tsx'
import { insertSnippet } from './views/rest.tsx'

/** Open, and where what is chosen goes */
export const palette = store<'tab' | 'beside' | null>(null)
interface Hit {
  key: string
  name: string
  sub: string
  icon: ReactNode
  run: () => unknown
  /** With Shift+Enter, where there are files */
  files?: () => unknown
}
export function Palette() {
  const open = palette.use()
  return open ? <Inner where={open === 'beside'} /> : null
}
function Inner({ where }: { where: boolean }) {
  const s = saved.use()
  const o = overviews.use()
  const [q, setQ] = useState('')
  const [at, setAt] = useState(0)
  const list = useRef<HTMLUListElement>(null)
  const now = tabs.get()
  const pane = now.tabs.find((x) => x.id === now.current)?.active
  const front = !!pane && typing.has(pane)
  const all = useMemo(() => {
    const out: Hit[] = []
    if (front)
      for (const x of s.snippets)
        out.push({
          key: x.id,
          name: x.name,
          sub: x.command,
          icon: <Play />,
          run: () => insertSnippet(x, true),
          files: () => insertSnippet(x, false),
        })
    const used = (x: Thing) => (x.kind === 'host' ? x.host.used : 0)
    const kinds = { host: 'SSH', server: t('Server'), site: t('Website'), vm: t('Virtual machine') }
    for (const x of listThings(s, o).sort((a, b) => used(b) - used(a)))
      out.push({
        key: x.key,
        name: x.name,
        sub: x.kind === 'host' ? x.sub : `${x.panel.name} · ${kinds[x.kind]}`,
        icon: <ThingIcon x={x} />,
        run: () => x.ways[0].run(where),
        files: () => x.ways[1].run(where),
      })
    out.push(
      ...(isPhone
        ? []
        : [
            {
              key: 'local',
              name: t('Local terminal'),
              sub: here(),
              icon: <SquareTerminal />,
              run: () => localShell(where),
            },
          ]),
      {
        key: 'files',
        name: t('Files'),
        sub: here(),
        icon: <Folder />,
        run: () => files({ kind: 'local' }, '', where),
      },
    )
    return out
  }, [s, o, front])
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const hits = all
    .filter((h) => words.every((w) => `${h.name} ${h.sub}`.toLowerCase().includes(w)))
    .slice(0, 60)
  useEffect(() => setAt(0), [q])
  useEffect(() => {
    // Newer browsers return a promise here. An effect must not, or closing this breaks the whole window.
    void list.current?.children[at]?.scrollIntoView({ block: 'nearest' })
  }, [at])
  const go = (h: Hit | undefined, second = false) => {
    if (!h) return
    palette.set(null)
    // After the dialog gave the focus back
    setTimeout(() => (second && h.files ? h.files() : h.run()), 30)
  }
  return (
    <Dialog
      open
      bare
      onClose={() => palette.set(null)}
      title={where ? t('Open beside') : t('Open something')}
    >
      <Input
        autoFocus
        aria-label={t('Search')}
        placeholder={t('Hosts, servers, websites, snippets')}
        value={q}
        onChange={(e) => setQ(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault()
            setAt((at + (e.key === 'ArrowDown' ? 1 : -1) + hits.length) % Math.max(1, hits.length))
          }
          if (e.key === 'Enter') {
            e.preventDefault()
            go(hits[at], e.shiftKey)
          }
        }}
      />
      <ul ref={list} className="mt-2 max-h-[50vh] overflow-x-hidden overflow-y-auto">
        {hits.map((h, i) => (
          <li key={h.key}>
            <button
              type="button"
              className={clsx(
                'flex min-h-10 w-full items-center gap-3 rounded-lg px-3 text-start [&>svg]:size-4 [&>svg]:flex-none [&>svg]:text-dim',
                i === at && 'bg-raise',
              )}
              onPointerMove={() => setAt(i)}
              onClick={(e) => go(h, e.shiftKey)}
            >
              {h.icon}
              <span className="min-w-0 max-w-[70%] flex-none truncate">{h.name}</span>
              <span className="min-w-0 flex-1 truncate text-end text-sm text-dim">{h.sub}</span>
            </button>
          </li>
        ))}
        {!hits.length && <li className="px-3 py-6 text-center text-dim">{t('Nothing found')}</li>}
      </ul>
      <p className="border-t px-3 pt-2.5 pointer-coarse:hidden text-xs text-dim">
        {t('Enter opens. Shift+Enter opens the files, or inserts a snippet without running it.')}
      </p>
    </Dialog>
  )
}
