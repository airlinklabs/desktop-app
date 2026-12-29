import { Boxes, Cpu, Folder, Globe, Play, Server, SquareTerminal } from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { hostName, overviews, saved } from './lib/core.ts'
import { files, localShell, serverConsole, shell, vmFiles, vmShell } from './lib/open.ts'
import { tabs } from './lib/tabs.ts'
import { t } from './panel/lib/i18n.ts'
import { clsx, Dialog, Input, store } from './panel/ui/core.tsx'
import { typing } from './panes/term.tsx'
import { insertSnippet } from './views/rest.tsx'

export const palette = store(false)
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
  return open ? <Inner /> : null
}
function Inner() {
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
    for (const h of [...s.hosts].filter((h) => !h.link).sort((a, b) => b.used - a.used))
      out.push({
        key: h.id,
        name: hostName(h),
        sub: `${h.user}@${h.address}`,
        icon: <Server />,
        run: () => shell(h),
        files: () => files({ kind: 'host', id: h.id }),
      })
    for (const p of s.panels) {
      for (const v of o[p.id]?.data?.vms ?? [])
        out.push({
          key: v.id,
          name: v.name,
          sub: `${p.name} · ${t('Virtual machine')}`,
          icon: <Cpu />,
          run: () => vmShell(p.id, v),
          files: () => vmFiles(p.id, v),
        })
      for (const x of o[p.id]?.data?.servers ?? [])
        out.push({
          key: x.id,
          name: x.name,
          sub: `${p.name} · ${x.kind === 'site' ? t('Website') : t('Server')}`,
          icon: x.kind === 'site' ? <Globe /> : <Boxes />,
          run: () => serverConsole(p.id, x),
          files: () => files({ kind: 'server', panel: p.id, id: x.id }, '/'),
        })
    }
    out.push(
      {
        key: 'local',
        name: t('Local terminal'),
        sub: t('This computer'),
        icon: <SquareTerminal />,
        run: localShell,
      },
      {
        key: 'files',
        name: t('Files'),
        sub: t('This computer'),
        icon: <Folder />,
        run: () => files({ kind: 'local' }),
      },
    )
    return out
  }, [s, o, front])
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const hits = all
    .filter((h) => words.every((w) => `${h.name} ${h.sub}`.toLowerCase().includes(w)))
    .slice(0, 60)
  useEffect(() => setAt(0), [q])
  useEffect(() => list.current?.children[at]?.scrollIntoView({ block: 'nearest' }), [at])
  const go = (h: Hit | undefined, second = false) => {
    if (!h) return
    palette.set(false)
    // After the dialog gave the focus back
    setTimeout(() => (second && h.files ? h.files() : h.run()), 30)
  }
  return (
    <Dialog open bare onClose={() => palette.set(false)} title={t('Open something')}>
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
      <ul ref={list} className="mt-2 max-h-[50vh] overflow-y-auto">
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
              <span className="min-w-0 flex-none truncate">{h.name}</span>
              <span className="min-w-0 flex-1 truncate text-end text-sm text-dim">{h.sub}</span>
            </button>
          </li>
        ))}
        {!hits.length && <li className="px-3 py-6 text-center text-dim">{t('Nothing found')}</li>}
      </ul>
      <p className="border-t px-3 pt-2.5 text-xs text-dim">
        {t('Enter opens. Shift+Enter opens the files, or inserts a snippet without running it.')}
      </p>
    </Dialog>
  )
}
