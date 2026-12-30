import { onBackButtonPress } from '@tauri-apps/api/app'
import {
  ArrowLeftRight,
  ArrowRightLeft,
  ChevronDown,
  Columns2,
  Ellipsis,
  FileText,
  Folder,
  Gamepad2,
  Settings as Gear,
  KeyRound,
  MonitorPlay,
  PanelLeft,
  Plus,
  Server,
  Share2,
  ShieldCheck,
  Smartphone,
  SquareCode,
  SquareTerminal,
  X,
} from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { linked, placeName, transfers, tray } from './lib/core.ts'
import { carried, carry, choice, type Hit, preview, setPartner } from './lib/dock.ts'
import { ghost, useDrop } from './lib/drag.ts'
import { call, onClosing, type Place } from './lib/ipc.ts'
import { follow } from './lib/links.ts'
import { loadMc, loadMcServers, mcStatus } from './lib/minecraft.ts'
import { files } from './lib/open.ts'
import { goPage, type Page, page } from './lib/page.ts'
import { isRoot, parent } from './lib/path.ts'
import { isPhone, phone, useNarrow } from './lib/phone.ts'
import { setLocal, useLocal } from './lib/prefs.ts'
import { stopScan } from './lib/scan.tsx'
import { start as share } from './lib/share.ts'
import {
  alone,
  type Content,
  close,
  closeTab,
  dockAt,
  focus,
  layout,
  leading,
  leaves,
  MAX,
  open,
  type Pane,
  reorder,
  resize,
  show,
  step,
  type Tab,
  tabs,
} from './lib/tabs.ts'
import { thing } from './lib/things.tsx'
import { Palette, palette } from './palette.tsx'
import { t } from './panel/lib/i18n.ts'
import { useMode } from './panel/lib/prefs.ts'
import {
  ContextMenu,
  clsx,
  confirm,
  IconButton,
  Logo,
  Menu,
  type MenuItem,
  toastError,
} from './panel/ui/core.tsx'
import { ConsolePane } from './panes/console.tsx'
import { EditorPane } from './panes/editor.tsx'
import { FilesPane } from './panes/files.tsx'
import { Places } from './panes/places.tsx'
import { ScreenPane } from './panes/screen.tsx'
import { TermPane } from './panes/term.tsx'
import { Safe } from './safe.tsx'
import { running, Tray } from './tray.tsx'
import { Codes } from './views/codes.tsx'
import { Connect } from './views/connect.tsx'
import { Devices } from './views/devices.tsx'
import { Hosts } from './views/hosts.tsx'
import { Minecraft } from './views/minecraft.tsx'
import { Forwards, Keys, Known, Settings, Snippets } from './views/rest.tsx'
import { UpdateButton, UpdateDialog } from './views/update.tsx'

const icons: Record<Content['type'], ReactNode> = {
  term: <SquareTerminal />,
  console: <SquareCode />,
  screen: <MonitorPlay />,
  files: <Folder />,
  editor: <FileText />,
}
/** The files that belong to what a pane shows. */
const placeOf = (c: Content): Place | null =>
  c.type === 'files' || c.type === 'editor'
    ? c.place
    : c.type === 'console'
      ? { kind: 'server', panel: c.panel, id: c.id }
      : c.type === 'screen'
        ? null
        : c.target.kind === 'host' || c.target.kind === 'local'
          ? c.target
          : null
/** What makes sense next to a pane. */
function beside(p: Pane): (MenuItem | false)[] {
  const c = p.content
  const place = placeOf(c)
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
      label: isPhone ? t('Files of this phone') : t('Files of this computer'),
      icon: <Folder />,
      onClick: () => void files({ kind: 'local' }, '', true),
    },
    {
      label: t('Something else'),
      icon: <Plus />,
      onClick: () => void palette.set('beside'),
    },
  ]
}
// Dropping one thing on another opens both.
setPartner(thing)

export function Shell() {
  const s = tabs.use()
  const now = page.use()
  const jobs = transfers.use().filter((v) => !v.quiet && running(v))
  const strip = useRef<HTMLDivElement>(null)
  const tab = s.tabs.find((x) => x.id === s.current)
  const { places } = useLocal()
  const narrow = useNarrow()
  usePhone()
  const front = tab ? s.panes[tab.active]! : null
  useEffect(() => {
    const go = () => void follow().catch(() => {})
    go()
    linked.addEventListener('link', go)
    return () => linked.removeEventListener('link', go)
  }, [])
  // The Hosts page offers Connect with Minecraft only for real Minecraft servers, so their list is kept close.
  useEffect(() => {
    const read = () => {
      void loadMc()
        .then((s) => (s.settings.enabled ? loadMcServers() : undefined))
        .catch(() => {})
    }
    read()
    const timer = setInterval(() => {
      if (!document.hidden && mcStatus.get()?.settings.enabled) void loadMcServers()
    }, 15_000)
    return () => clearInterval(timer)
  }, [])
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
          ? () => palette.set('tab')
          : soft && k === 't'
            ? () => palette.set('tab')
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
    <div data-part="window" className="flex h-full flex-col bg-bg">
      <header
        data-strip
        data-part="head"
        className="flex h-11 flex-none items-center gap-1 border-b bg-side px-2 pointer-coarse:h-13"
      >
        <Head on={!tab} short={narrow} />
        {narrow && <Open />}
        {tab && !narrow && (
          <IconButton
            size="sm"
            label={places ? t('Hide places') : t('Show places')}
            icon={<PanelLeft className="size-4" />}
            onClick={() => setLocal({ places: !places })}
          />
        )}
        <div
          ref={strip}
          role="tablist"
          hidden={narrow}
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
          onClick={() => palette.set('tab')}
        />
        <span className="flex-1" />
        <UpdateButton />
        {front && sharable(front.content) && (
          <IconButton
            size="sm"
            label={t('Share this terminal')}
            icon={<Share2 className="size-4" />}
            onClick={() => void share(front.id).catch(toastError)}
          />
        )}
        {tab && !narrow && leaves(tab.root).length < MAX && (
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
          {!narrow && <Nav now={now} />}
          <div data-scroll data-part="sheet" className="min-w-0 flex-1 overflow-x-hidden overflow-y-auto">
            <div className={clsx('mx-auto max-w-6xl', narrow ? 'px-4 py-5' : 'px-7 py-6')}>
              <Safe key={now}>
                {now === 'hosts' && <Hosts />}
                {now === 'minecraft' && <Minecraft />}
                {now === 'forwards' && <Forwards />}
                {now === 'keys' && <Keys />}
                {now === 'snippets' && <Snippets />}
                {now === 'known' && <Known />}
                {now === 'devices' && <Devices />}
                {now === 'settings' && <Settings />}
              </Safe>
            </div>
          </div>
        </div>
        <div className={clsx('absolute inset-0 flex', !tab && 'hidden')}>
          {places && front && !narrow && (
            <Places
              place={placeOf(front.content)}
              path={front.content.type === 'files' ? front.content.path : ''}
              go={front.content.type === 'files' ? (p, x) => leading.get(front.id)?.(p, x) : null}
            />
          )}
          <Panes />
        </div>
      </main>
      {narrow && !tab && <Bottom now={now} />}
      <Tray />
      <Safe>
        <Palette />
      </Safe>
      <Connect />
      <Codes />
      <UpdateDialog />
      <Ghost />
      <Carried />
      <Chooser />
    </div>
  )
}
const sharable = (c: Content) => c.type === 'console' || (c.type === 'term' && c.target.kind !== 'guest')
/** Back, staying awake and the color behind the bars: what only a phone wants. */
function usePhone() {
  const mode = useMode()
  const { theme } = useLocal()
  const { panes } = tabs.use()
  const moving = transfers.use().some(running)
  const open = Object.values(panes).filter(
    (p) => p.content.type === 'term' || p.content.type === 'console' || p.content.type === 'screen',
  )
  const busy = open.length > 0 || moving
  useEffect(() => {
    if (!isPhone) return
    const text = getComputedStyle(document.documentElement).getPropertyValue('--side').trim()
    void phone('look', { text, on: mode === 'dark' }).catch(() => {})
  }, [mode, theme])
  useEffect(() => {
    if (!isPhone) return
    const text = t('Connections stay open')
    void phone('busy', { on: busy, text }).catch(() => {})
  }, [busy])
  useEffect(() => {
    if (!isPhone) return
    const l = onBackButtonPress(() => {
      if (stopScan()) return
      if (document.querySelector('[role=dialog],[role=menu],[role=alertdialog]'))
        return void (document.activeElement ?? document.body).dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
        )
      if (tray.get()) return tray.set(false)
      const s = tabs.get()
      const id = s.tabs.find((x) => x.id === s.current)?.active
      const c = id ? s.panes[id]?.content : undefined
      if (id && c?.type === 'files' && !isRoot(c.path)) return leading.get(id)?.(c.place, parent(c.path))
      if (s.current) return show(null)
      if (page.get() !== 'hosts') return goPage('hosts')
      void phone('home')
    })
    return () => void l.then((x) => x.unregister())
  }, [])
}
/** On a phone one thing fills the screen. This says which one, and leads to the others. */
function Open() {
  const s = tabs.use()
  const tab = s.tabs.find((x) => x.id === s.current)
  const now = tab ? s.panes[tab.active] : undefined
  const all = s.tabs.flatMap((x) => leaves(x.root)).map((id) => s.panes[id]!)
  if (!all.length) return null
  return (
    <Menu
      trigger={
        <button
          type="button"
          className="flex h-10 min-w-0 items-center gap-2 rounded-md px-2 [&>svg]:size-4 [&>svg]:flex-none"
        >
          {now && icons[now.content.type]}
          <span className="truncate">{now?.title ?? t('Open ({n})', { n: all.length })}</span>
          <ChevronDown />
        </button>
      }
      items={[
        ...all.map((p) => ({
          label: p.title,
          icon: icons[p.content.type],
          checked: p.id === now?.id,
          onClick: () => focus(p.id),
        })),
        '-',
        ...(now ? beside(now) : []),
        !now && { label: t('Open something'), icon: <Plus />, onClick: () => palette.set('tab') },
        '-',
        !!now && {
          label: t('Close {name}', { name: now.title }),
          icon: <X />,
          onClick: () => void close(now.id),
        },
      ]}
    />
  )
}
function Bottom({ now }: { now: Page }) {
  const look = (on: boolean) =>
    clsx(
      'flex h-14 flex-1 flex-col items-center justify-center gap-1 text-xs [&>svg]:size-5',
      on ? 'text-ink' : 'text-dim',
    )
  const go = (p: Page, label: string, icon: ReactNode) => (
    <button
      type="button"
      aria-current={now === p ? 'page' : undefined}
      className={look(now === p)}
      onClick={() => goPage(p)}
    >
      {icon}
      {label}
    </button>
  )
  return (
    <nav aria-label={t('Areas')} className="flex flex-none border-t bg-side">
      {go('hosts', t('Hosts'), <Server />)}
      <button type="button" className={look(false)} onClick={() => files({ kind: 'local' })}>
        <Folder />
        {t('Files')}
      </button>
      {go('devices', t('Devices'), <Smartphone />)}
      <Menu
        trigger={
          <button
            type="button"
            className={look(['minecraft', 'forwards', 'keys', 'snippets', 'known', 'settings'].includes(now))}
          >
            <Ellipsis />
            {t('More')}
          </button>
        }
        items={[
          { label: t('Minecraft'), icon: <Gamepad2 />, onClick: () => goPage('minecraft') },
          { label: t('Snippets'), icon: <SquareCode />, onClick: () => goPage('snippets') },
          { label: t('Keys'), icon: <KeyRound />, onClick: () => goPage('keys') },
          { label: t('Port forwarding'), icon: <ArrowLeftRight />, onClick: () => goPage('forwards') },
          { label: t('Known hosts'), icon: <ShieldCheck />, onClick: () => goPage('known') },
          { label: t('Settings'), icon: <Gear />, onClick: () => goPage('settings') },
        ]}
      />
    </nav>
  )
}
function Head({ on, short }: { on: boolean; short: boolean }) {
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
      <Logo className="h-4" /> {!short && 'Airlink'}
    </button>
  )
}
function Nav({ now }: { now: Page }) {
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
      data-part="side"
      aria-label={t('Areas')}
      className="flex w-(--sidebar) flex-none flex-col gap-0.5 overflow-y-auto border-e bg-side p-3"
    >
      {row('hosts', t('Hosts'), <Server />)}
      {row('minecraft', t('Minecraft'), <Gamepad2 />)}
      {row('files', t('Files'), <Folder />)}
      {row('forwards', t('Port forwarding'), <ArrowLeftRight />)}
      <span className="my-2 h-px bg-line" />
      {row('keys', t('Keys'), <KeyRound />)}
      {row('snippets', t('Snippets'), <SquareCode />)}
      {row('known', t('Known hosts'), <ShieldCheck />)}
      <span className="flex-1" />
      {row('devices', t('Devices'), <Smartphone />)}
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
    carry(
      e,
      () => ({ title: p.title, tab: tab.id }),
      (x, y) => {
        const bar = strip.current?.getBoundingClientRect()
        if (!bar || y > bar.bottom + 12) {
          if (before && before !== tab.id && tabs.get().current === tab.id) show(before)
          return false
        }
        show(tab.id)
        const all = [...strip.current!.querySelectorAll<HTMLElement>('[data-tab]')]
        const next = all.find((el) => {
          const b = el.getBoundingClientRect()
          return el.dataset.tab !== tab.id && x < b.left + b.width / 2
        })
        reorder(tab.id, next?.dataset.tab ?? null)
        return true
      },
    )
  }
  const size = leaves(tab.root).length
  const others = tabs.get().tabs.filter((x) => x !== tab)
  return (
    <ContextMenu
      items={[
        { label: t('Duplicate'), onClick: () => void open(p.content, p.title) },
        ...others
          .filter((x) => leaves(x.root).length + size <= MAX)
          .slice(0, 8)
          .map((x) => ({
            label: t('Put next to {name}', { name: panes[x.active]!.title }),
            onClick: () => dockAt({ tab: tab.id }, x.active, 'right'),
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
        {size > 1 && <span className="text-xs text-dim">{size}</span>}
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
  const narrow = useNarrow()
  const box = useRef<HTMLDivElement>(null)
  const tab = s.tabs.find((x) => x.id === s.current)
  const { bars } = tab ? layout(tab.root) : { bars: [] }
  const pull = (bar: (typeof bars)[number]) => (e: React.PointerEvent) => {
    e.preventDefault()
    const b = box.current!.getBoundingClientRect()
    setSizing(true)
    const go = (m: PointerEvent) => {
      const { area } = bar
      const v =
        bar.axis === 'x'
          ? ((((m.clientX - b.left) / b.width) * 100 - area.left) / area.width) * 100
          : ((((m.clientY - b.top) / b.height) * 100 - area.top) / area.height) * 100
      resize(bar.id, Math.max(12, Math.min(88, v)))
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
    <div ref={box} data-part="sheet" className="relative min-w-0 flex-1 overflow-hidden">
      {all.map((p) => {
        const home = s.tabs.find((x) => leaves(x.root).includes(p.id))
        if (!home) return null
        const r = narrow ? layout(p.id).panes[p.id]! : layout(home.root).panes[p.id]!
        const visible = home === tab && (!narrow || home.active === p.id)
        const active = visible && home.active === p.id
        const count = leaves(home.root).length
        const split = count > 1 && !narrow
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
                  'flex h-8 flex-none cursor-grab items-center gap-2 border-b bg-side ps-3 pe-1 text-sm [&>svg]:size-3.5',
                  !active && 'text-dim',
                )}
                onPointerDown={(e) =>
                  !(e.target as HTMLElement).closest('button') &&
                  carry(e, () => ({ title: p.title, pane: p.id }))
                }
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
                    ...(count < MAX ? beside(p) : []),
                    '-',
                    { label: t('Into a tab of its own'), onClick: () => alone(p.id) },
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
              <Safe>
                {p.content.type === 'term' && <TermPane {...props} />}
                {p.content.type === 'console' && <ConsolePane {...props} />}
                {p.content.type === 'screen' && <ScreenPane {...props} />}
                {p.content.type === 'files' && <FilesPane {...props} />}
                {p.content.type === 'editor' && <EditorPane {...props} />}
              </Safe>
            </div>
          </section>
        )
      })}
      {(narrow ? [] : bars).map((b) => (
        <div
          key={b.id}
          aria-hidden
          data-bar={b.axis}
          className={clsx(
            'absolute z-10 hover:bg-info/30',
            b.axis === 'x'
              ? 'w-2 -translate-x-1/2 cursor-col-resize'
              : 'h-2 -translate-y-1/2 cursor-row-resize',
          )}
          style={
            b.axis === 'x'
              ? {
                  left: `${b.area.left + (b.area.width * b.at) / 100}%`,
                  top: `${b.area.top}%`,
                  height: `${b.area.height}%`,
                }
              : {
                  top: `${b.area.top + (b.area.height * b.at) / 100}%`,
                  left: `${b.area.left}%`,
                  width: `${b.area.width}%`,
                }
          }
          onPointerDown={pull(b)}
        />
      ))}
      <Preview />
    </div>
  )
}
/** Shows where a pane would go. */
function Preview() {
  const r = preview(carried.use()?.hit ?? null)
  if (!r) return null
  return (
    <div
      aria-hidden
      data-preview
      className="pointer-events-none absolute z-20 p-1 transition-all duration-100"
      style={{ left: `${r.left}%`, top: `${r.top}%`, width: `${r.width}%`, height: `${r.height}%` }}
    >
      <div className="size-full rounded-lg border-2 border-info bg-info/15" />
    </div>
  )
}
const Tag = ({ x, y, icon, children }: { x: number; y: number; icon?: ReactNode; children: ReactNode }) => (
  <div
    aria-hidden
    className="pointer-events-none fixed z-60 flex max-w-80 items-center gap-2 rounded-md border bg-raise px-3 py-1.5 text-sm shadow-float"
    style={{ left: Math.min(x + 12, innerWidth - 200), top: Math.min(y + 10, innerHeight - 44) }}
  >
    {icon}
    <span className="truncate">{children}</span>
  </div>
)
/** What is carried, and what letting go would do. */
function Carried() {
  const c = carried.use()
  if (!c) return null
  const says = (h: Hit | null) => {
    if (!h) return ''
    if (h.at === 'side')
      return {
        left: t('Open on the left'),
        right: t('Open on the right'),
        top: t('Open above'),
        bottom: t('Open below'),
      }[h.side]
    if (h.at === 'swap') return t('Swap')
    if (h.at === 'strip') return t('In a new tab')
    if (h.at === 'thing') return t('Open both side by side')
    return ''
  }
  const text = says(c.hit)
  return (
    <Tag x={c.x} y={c.y}>
      {c.title}
      {text && <span className="ms-2 text-dim">{text}</span>}
    </Tag>
  )
}
/** Asks after a drop how it should open: as a terminal or console, or its files. */
function Chooser() {
  const c = choice.use()
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!c) return
    box.current?.querySelector('button')?.focus()
    const out = (e: Event) => !box.current?.contains(e.target as Node) && choice.set(null)
    const key = (e: KeyboardEvent) => {
      const all = [...(box.current?.querySelectorAll('button') ?? [])]
      const at = all.indexOf(document.activeElement as HTMLButtonElement)
      if (e.key === 'Escape') choice.set(null)
      else if (e.key === 'ArrowDown' || e.key === 'ArrowUp')
        all[(at + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus()
      else return
      e.preventDefault()
      e.stopPropagation()
    }
    addEventListener('pointerdown', out, true)
    addEventListener('keydown', key, true)
    return () => {
      removeEventListener('pointerdown', out, true)
      removeEventListener('keydown', key, true)
    }
  }, [c])
  if (!c) return null
  return (
    <div
      ref={box}
      role="dialog"
      aria-label={c.title}
      className="layer fixed z-50 min-w-48 rounded-xl border bg-panel p-1.5 shadow-float"
      style={{
        left: Math.max(8, Math.min(c.x - 24, innerWidth - 220)),
        top: Math.max(8, Math.min(c.y - 16, innerHeight - 52 - c.ways.length * 40)),
      }}
    >
      <p className="truncate px-3 py-1.5 text-sm text-dim">{c.title}</p>
      {c.ways.map((w) => (
        <button
          key={w.label}
          type="button"
          className="flex min-h-9 w-full items-center gap-3 rounded-lg px-3 text-start hover:bg-raise focus-visible:bg-raise [&>svg]:size-4"
          onClick={() => {
            choice.set(null)
            void w.run()
          }}
        >
          {w.icon}
          {w.label}
        </button>
      ))}
    </div>
  )
}
function Ghost() {
  const g = ghost.use()
  if (!g) return null
  return (
    <Tag x={g.x} y={g.y} icon={g.copy && <Plus className="size-3.5 flex-none text-ok" />}>
      {g.text}
    </Tag>
  )
}
