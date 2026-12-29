import {
  ArrowLeftRight,
  ArrowRightLeft,
  Columns2,
  FileText,
  Folder,
  Settings as Gear,
  KeyRound,
  LayoutGrid,
  Plus,
  Server,
  ShieldCheck,
  SquareCode,
  SquareTerminal,
  X,
} from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { placeName, saved, transfers, tray } from './lib/core.ts'
import { ghost, useDrop } from './lib/drag.ts'
import { call, onClosing } from './lib/ipc.ts'
import { files } from './lib/open.ts'
import {
  type Content,
  close,
  closeTab,
  focus,
  MAX,
  merge,
  move,
  open,
  type Pane,
  patchTab,
  rects,
  reorder,
  show,
  step,
  type Tab,
  tabs,
} from './lib/tabs.ts'
import { Palette, palette } from './palette.tsx'
import { t } from './panel/lib/i18n.ts'
import { ContextMenu, clsx, confirm, IconButton, Logo, Menu, type MenuItem, store } from './panel/ui/core.tsx'
import { ConsolePane } from './panes/console.tsx'
import { EditorPane } from './panes/editor.tsx'
import { FilesPane } from './panes/files.tsx'
import { TermPane } from './panes/term.tsx'
import { running, Tray } from './tray.tsx'
import { Airlink } from './views/airlink.tsx'
import { Hosts } from './views/hosts.tsx'
import { Forwards, Keys, Known, Settings, Snippets } from './views/rest.tsx'

export type Page = 'hosts' | 'airlink' | 'forwards' | 'keys' | 'snippets' | 'known' | 'settings'
export const page = store<Page>('hosts')
export const goPage = (p: Page) => {
  page.set(p)
  show(null)
}
const icons: Record<Content['type'], ReactNode> = {
  term: <SquareTerminal />,
  console: <SquareCode />,
  files: <Folder />,
  editor: <FileText />,
}
/** What makes sense next to a pane. */
function beside(p: Pane): (MenuItem | false)[] {
  const c = p.content
  const place =
    c.type === 'files' || c.type === 'editor'
      ? c.place
      : c.type === 'console'
        ? ({ kind: 'server', panel: c.panel, id: c.id } as const)
        : c.target.kind === 'host' || c.target.kind === 'local'
          ? c.target
          : null
  return [
    c.type === 'term' && {
      label: t('Another terminal'),
      icon: <SquareTerminal />,
      onClick: () => void open({ type: 'term', target: c.target }, p.title, true),
    },
    c.type !== 'term' &&
      place?.kind === 'host' && {
        label: t('Terminal'),
        icon: <SquareTerminal />,
        onClick: () => void open({ type: 'term', target: place }, placeName(place), true),
      },
    c.type !== 'console' &&
      place?.kind === 'server' && {
        label: t('Console'),
        icon: <SquareCode />,
        onClick: () =>
          void open({ type: 'console', panel: place.panel, id: place.id }, placeName(place), true),
      },
    !!place && {
      label: t('Files of {name}', { name: placeName(place) }),
      icon: <Folder />,
      onClick: () => void files(place, '', true),
    },
    place?.kind !== 'local' && {
      label: t('Files of this computer'),
      icon: <Folder />,
      onClick: () => void files({ kind: 'local' }, '', true),
    },
  ]
}

export function Shell() {
  const s = tabs.use()
  const now = page.use()
  const jobs = transfers.use().filter((v) => !v.quiet && running(v))
  const strip = useRef<HTMLDivElement>(null)
  const tab = s.tabs.find((x) => x.id === s.current)
  useEffect(() => {
    const keys = (e: KeyboardEvent) => {
      const mac = navigator.platform.startsWith('Mac')
      const main = mac ? e.metaKey : e.ctrlKey
      const k = e.key.toLowerCase()
      // In a terminal plain Ctrl+letter belongs to the shell.
      const inTerm = !!(e.target as HTMLElement).closest?.('.xterm')
      const soft = main && (mac || e.shiftKey || !inTerm)
      const does =
        soft && (k === 'k' || (k === 'p' && e.shiftKey))
          ? () => palette.set(true)
          : soft && k === 't'
            ? () => palette.set(true)
            : soft && k === 'w'
              ? () => {
                  const c = tabs.get()
                  const x = c.tabs.find((y) => y.id === c.current)
                  if (x) void close(x.active)
                }
              : e.ctrlKey && k === 'tab'
                ? () => step(e.shiftKey ? -1 : 1)
                : main && !e.shiftKey && /^[1-9]$/.test(k) && !inTerm
                  ? () => show(k === '1' ? null : (tabs.get().tabs[Number(k) - 2]?.id ?? tabs.get().current))
                  : null
      if (does) {
        e.preventDefault()
        e.stopPropagation()
        return does()
      }
      // Keys of a browser that a program does not have
      if (k === 'f5' || (main && ['r', 'p', 'g', 'j', 'u'].includes(k) && !inTerm)) e.preventDefault()
    }
    const menu = (e: MouseEvent) => {
      if (!(e.target as HTMLElement).closest('input,textarea,.selectable,.cm-editor')) e.preventDefault()
    }
    addEventListener('keydown', keys, true)
    addEventListener('contextmenu', menu)
    const off = onClosing(async (busy) => {
      const ok = await confirm({
        title: t('Close Airlink?'),
        body: busy.transfers
          ? t('Files are still being copied. They would be incomplete.')
          : t('{n, plural, one {# connection is} other {# connections are}} still open.', {
              n: busy.sessions,
            }),
        action: t('Close'),
        danger: busy.transfers > 0,
      })
      await call(ok ? 'quit' : 'stay')
    })
    return () => {
      removeEventListener('keydown', keys, true)
      removeEventListener('contextmenu', menu)
      void off.then((f) => f())
    }
  }, [])
  const total = jobs.reduce((n, v) => n + v.bytes, 0)
  const done = jobs.reduce((n, v) => n + v.bytesDone, 0)
  return (
    <div className="flex h-full flex-col bg-bg">
      <header className="flex h-11 flex-none items-center gap-1 border-b bg-side px-2">
        <Head on={!tab} />
        <div
          ref={strip}
          role="tablist"
          className="flex min-w-0 items-center gap-1 overflow-x-auto [scrollbar-width:none]"
        >
          {s.tabs.map((x) => (
            <TabButton key={x.id} tab={x} panes={s.panes} on={x === tab} strip={strip} />
          ))}
        </div>
        <IconButton
          size="sm"
          label={t('Open something')}
          icon={<Plus className="size-4" />}
          onClick={() => palette.set(true)}
        />
        <span className="flex-1" />
        {tab && tab.panes.length < MAX && (
          <Menu
            trigger={
              <button
                type="button"
                aria-label={t('Open beside')}
                title={t('Open beside')}
                className="grid size-8 flex-none place-items-center rounded-md hover:bg-raise"
              >
                <Columns2 className="size-4" />
              </button>
            }
            items={beside(s.panes[tab.active]!)}
          />
        )}
        <button
          type="button"
          aria-label={t('Transfers')}
          title={t('Transfers')}
          className="flex h-8 flex-none items-center gap-2 rounded-md px-2 text-sm hover:bg-raise"
          onClick={() => tray.set(!tray.get())}
        >
          <ArrowRightLeft className="size-4" />
          {jobs.length > 0 && <span>{total ? `${Math.floor((done / total) * 100)} %` : '…'}</span>}
        </button>
      </header>
      <main className="relative min-h-0 flex-1">
        <div className={clsx('absolute inset-0 flex', tab && 'hidden')}>
          <Nav now={now} />
          <div className="min-w-0 flex-1 overflow-y-auto">
            <div className="mx-auto max-w-6xl px-7 py-6">
              {/* Stays alive, so it is current when somebody comes back */}
              <div hidden={now !== 'airlink'}>
                <Airlink visible={now === 'airlink' && !tab} />
              </div>
              {now === 'hosts' && <Hosts />}
              {now === 'forwards' && <Forwards />}
              {now === 'keys' && <Keys />}
              {now === 'snippets' && <Snippets />}
              {now === 'known' && <Known />}
              {now === 'settings' && <Settings />}
            </div>
          </div>
        </div>
        <Panes />
      </main>
      <Tray />
      <Palette />
      <Ghost />
    </div>
  )
}
function Head({ on }: { on: boolean }) {
  const ref = useDrop({ into: () => null, rest: () => show(null) })
  return (
    <button
      ref={ref}
      type="button"
      aria-label={t('Start page')}
      aria-current={on || undefined}
      className={clsx(
        'flex h-8 flex-none items-center gap-2 rounded-md px-2.5 font-semibold',
        on ? 'bg-raise' : 'hover:bg-raise/60',
      )}
      onClick={() => show(null)}
    >
      <Logo className="h-4" /> Airlink
    </button>
  )
}
function Nav({ now }: { now: Page }) {
  const { panels } = saved.use()
  const row = (p: Page | 'files', label: string, icon: ReactNode) => (
    <button
      type="button"
      aria-current={now === p ? 'page' : undefined}
      className={clsx(
        'flex min-h-(--control) w-full items-center gap-3 rounded-md px-3 text-start [&>svg]:size-4 [&>svg]:flex-none',
        now === p ? 'bg-raise font-medium' : 'text-dim hover:bg-raise/60 hover:text-ink',
      )}
      onClick={() => (p === 'files' ? files({ kind: 'local' }) : goPage(p))}
    >
      {icon}
      <span className="truncate">{label}</span>
    </button>
  )
  return (
    <nav
      aria-label={t('Areas')}
      className="flex w-(--sidebar) flex-none flex-col gap-0.5 overflow-y-auto border-e bg-side p-3"
    >
      {row('hosts', t('Hosts'), <Server />)}
      {row('airlink', panels.length === 1 ? panels[0]!.name || 'Airlink' : 'Airlink', <LayoutGrid />)}
      {row('files', t('Files'), <Folder />)}
      {row('forwards', t('Port forwarding'), <ArrowLeftRight />)}
      <span className="my-2 h-px bg-line" />
      {row('keys', t('Keys'), <KeyRound />)}
      {row('snippets', t('Snippets'), <SquareCode />)}
      {row('known', t('Known hosts'), <ShieldCheck />)}
      <span className="flex-1" />
      {row('settings', t('Settings'), <Gear />)}
    </nav>
  )
}
function TabButton({
  tab,
  panes,
  on,
  strip,
}: {
  tab: Tab
  panes: Record<string, Pane>
  on: boolean
  strip: React.RefObject<HTMLDivElement | null>
}) {
  const p = panes[tab.active]!
  const drop = useDrop({ into: () => null, rest: () => show(tab.id) })
  const el = useRef<HTMLDivElement | null>(null)
  useEffect(() => {
    if (on) el.current?.scrollIntoView({ inline: 'nearest', block: 'nearest' })
  }, [on])
  /** Sideways changes the order. Down onto the open tab puts both next to each other. */
  const drag = (e: React.PointerEvent) => {
    if (e.button === 1) {
      e.preventDefault()
      return void closeTab(tab.id)
    }
    if (e.button !== 0) return
    const before = tabs.get().current
    focus(tab.active)
    const [sx, sy] = [e.clientX, e.clientY]
    let moved = false
    const go = (m: PointerEvent) => {
      if (!moved && Math.hypot(m.clientX - sx, m.clientY - sy) < 6) return
      moved = true
      document.body.classList.add('dragging')
      const down = m.clientY > 70 && !!before && before !== tab.id
      ghost.set({ x: m.clientX, y: m.clientY, text: p.title, copy: false })
      if (down) show(before)
      else {
        show(tab.id)
        const all = [...(strip.current?.querySelectorAll<HTMLElement>('[data-tab]') ?? [])]
        const next = all.find((x) => {
          const b = x.getBoundingClientRect()
          return x.dataset.tab !== tab.id && m.clientX < b.left + b.width / 2
        })
        reorder(tab.id, next?.dataset.tab ?? null)
      }
    }
    const end = (m: PointerEvent) => {
      removeEventListener('pointermove', go)
      removeEventListener('pointerup', end)
      removeEventListener('pointercancel', end)
      document.body.classList.remove('dragging')
      ghost.set(null)
      if (moved && m.type === 'pointerup' && m.clientY > 70 && before && before !== tab.id)
        merge(tab.id, before)
    }
    addEventListener('pointermove', go)
    addEventListener('pointerup', end)
    addEventListener('pointercancel', end)
  }
  const others = tabs.get().tabs.filter((x) => x !== tab)
  return (
    <ContextMenu
      items={[
        { label: t('Duplicate'), onClick: () => void open(p.content, p.title) },
        ...others
          .filter((x) => x.panes.length + tab.panes.length <= MAX)
          .slice(0, 8)
          .map((x) => ({
            label: t('Put next to {name}', { name: panes[x.active]!.title }),
            onClick: () => merge(tab.id, x.id),
          })),
        '-',
        {
          label: t('Close other tabs'),
          disabled: !others.length,
          onClick: async () => {
            for (const x of others) await closeTab(x.id)
          },
        },
        { label: t('Close'), onClick: () => void closeTab(tab.id) },
      ]}
    >
      <div
        ref={(x) => {
          el.current = x
          drop(x)
        }}
        data-tab={tab.id}
        role="tab"
        aria-selected={on}
        tabIndex={0}
        title={p.title}
        className={clsx(
          'group flex h-8 max-w-52 min-w-28 flex-none items-center gap-2 rounded-md ps-2.5 pe-1 text-sm [&>svg]:size-4 [&>svg]:flex-none',
          on ? 'bg-raise' : 'text-dim hover:bg-raise/60 hover:text-ink',
        )}
        onPointerDown={drag}
        onKeyDown={(e) => e.key === 'Enter' && focus(tab.active)}
      >
        {icons[p.content.type]}
        <span className="min-w-0 flex-1 truncate">{p.title}</span>
        {tab.panes.length > 1 && <span className="text-xs text-dim">{tab.panes.length}</span>}
        <button
          type="button"
          aria-label={t('Close {name}', { name: p.title })}
          className="grid size-6 flex-none place-items-center rounded text-dim hover:bg-panel hover:text-ink"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => void closeTab(tab.id)}
        >
          <X className="size-3.5" />
        </button>
      </div>
    </ContextMenu>
  )
}
/** All panes lie side by side in one layer. Moving one to another tab changes only its place, so it keeps running. */
function Panes() {
  const s = tabs.use()
  const [sizing, setSizing] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  const tab = s.tabs.find((x) => x.id === s.current)
  const pull = (axis: 'x' | 'y') => (e: React.PointerEvent) => {
    e.preventDefault()
    const b = box.current!.getBoundingClientRect()
    setSizing(true)
    const go = (m: PointerEvent) => {
      const v = axis === 'x' ? ((m.clientX - b.left) / b.width) * 100 : ((m.clientY - b.top) / b.height) * 100
      patchTab(tab!.id, { [axis]: Math.max(15, Math.min(85, v)) })
    }
    const end = () => {
      setSizing(false)
      removeEventListener('pointermove', go)
      removeEventListener('pointerup', end)
      removeEventListener('pointercancel', end)
    }
    addEventListener('pointermove', go)
    addEventListener('pointerup', end)
    addEventListener('pointercancel', end)
  }
  // In a fixed order, so nothing is mounted again when tabs change places.
  const all = Object.values(s.panes)
  return (
    <div ref={box} className={clsx('absolute inset-0 overflow-hidden', !tab && 'hidden')}>
      {all.map((p) => {
        const home = s.tabs.find((x) => x.panes.includes(p.id))
        if (!home) return null
        const r = rects(home)[home.panes.indexOf(p.id)]!
        const visible = home === tab
        const active = visible && home.active === p.id
        const split = home.panes.length > 1
        const props = { pane: p, visible, active }
        return (
          <section
            key={p.id}
            data-pane={p.id}
            aria-label={p.title}
            className={clsx(
              'absolute flex flex-col overflow-hidden',
              !visible && 'invisible',
              split && 'border-e border-b',
            )}
            style={{ left: `${r.left}%`, top: `${r.top}%`, width: `${r.width}%`, height: `${r.height}%` }}
            onPointerDownCapture={() => focus(p.id)}
            onFocusCapture={() => visible && focus(p.id)}
          >
            {split && (
              <header
                className={clsx(
                  'flex h-8 flex-none items-center gap-2 border-b bg-side ps-3 pe-1 text-sm [&>svg]:size-3.5',
                  !active && 'text-dim',
                )}
              >
                {icons[p.content.type]}
                <span className="min-w-0 flex-1 truncate">{p.title}</span>
                <Menu
                  trigger={
                    <button
                      type="button"
                      aria-label={t('More actions')}
                      className="grid size-6 place-items-center rounded hover:bg-raise"
                    >
                      <Columns2 className="size-3.5" />
                    </button>
                  }
                  items={[
                    ...(home.panes.length < MAX ? beside(p) : []),
                    '-',
                    { label: t('Into a tab of its own'), onClick: () => move(p.id, null) },
                  ]}
                />
                <button
                  type="button"
                  aria-label={t('Close {name}', { name: p.title })}
                  className="grid size-6 place-items-center rounded hover:bg-raise"
                  onClick={() => void close(p.id)}
                >
                  <X className="size-3.5" />
                </button>
              </header>
            )}
            <div className={clsx('min-h-0 flex-1', sizing && 'pointer-events-none')}>
              {p.content.type === 'term' && <TermPane {...props} />}
              {p.content.type === 'console' && <ConsolePane {...props} />}
              {p.content.type === 'files' && <FilesPane {...props} />}
              {p.content.type === 'editor' && <EditorPane {...props} />}
            </div>
          </section>
        )
      })}
      {tab && tab.panes.length > 1 && (
        <div
          aria-hidden
          className="absolute inset-y-0 z-10 w-2 -translate-x-1/2 cursor-col-resize hover:bg-info/30"
          style={{ left: `${tab.x}%` }}
          onPointerDown={pull('x')}
        />
      )}
      {tab && tab.panes.length > 2 && (
        <div
          aria-hidden
          className="absolute end-0 z-10 h-2 -translate-y-1/2 cursor-row-resize hover:bg-info/30"
          style={{ top: `${tab.y}%`, left: tab.panes.length === 3 ? `${tab.x}%` : 0 }}
          onPointerDown={pull('y')}
        />
      )}
    </div>
  )
}
function Ghost() {
  const g = ghost.use()
  if (!g) return null
  return (
    <div
      aria-hidden
      className="pointer-events-none fixed z-60 flex max-w-64 items-center gap-2 rounded-md border bg-raise px-3 py-1.5 text-sm shadow-float"
      style={{ left: g.x + 12, top: g.y + 10 }}
    >
      {g.copy && <Plus className="size-3.5 flex-none text-ok" />}
      <span className="truncate">{g.text}</span>
    </div>
  )
}
