import {
  Check,
  ChevronRight,
  ExternalLink,
  Folder,
  FolderInput,
  Gamepad2,
  Import,
  KeySquare,
  MonitorPlay,
  Play,
  Plus,
  QrCode,
  RotateCw,
  Search,
  Share2,
  ShieldCheck,
  Square,
  SquareCode,
  SquareTerminal,
  Star,
  Trash2,
  X,
} from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Frame } from '../lib/box.tsx'
import { change, hostName, loadPanel, overviews, saved } from '../lib/core.ts'
import { carry } from '../lib/dock.ts'
import { useDrop } from '../lib/drag.ts'
import { call, codeOf, type Host, type HostInput, type Panel, type Vm } from '../lib/ipc.ts'
import { code, connecting } from '../lib/links.ts'
import { connectMc, mcServers } from '../lib/minecraft.ts'
import { inPanel, localShell, machine, screen, serial, shell, vmShell } from '../lib/open.ts'
import { goPage } from '../lib/page.ts'
import { isPhone, useNarrow } from '../lib/phone.ts'
import { getLocal, setLocal, useLocal } from '../lib/prefs.ts'
import { isOn, stateOf } from '../lib/state.ts'
import { tabs } from '../lib/tabs.ts'
import { type Kind, loadOf, type Thing, ThingIcon, useThings } from '../lib/things.tsx'
import { t } from '../panel/lib/i18n.ts'
import {
  Badge,
  Button,
  Checkbox,
  ContextMenu,
  clsx,
  confirm,
  Dialog,
  EmptyState,
  errorText,
  Field,
  Form,
  IconButton,
  Input,
  Logo,
  Menu,
  type MenuItem,
  Note,
  PageHeader,
  PasswordInput,
  Segmented,
  Select,
  Skeleton,
  Textarea,
  toastError,
} from '../panel/ui/core.tsx'
import { Power, powerAll, powerItems } from '../panes/console.tsx'
import { scan, sharing } from './codes.tsx'
import { importSsh } from './import.ts'
import { Tile } from './tile.tsx'

const asInput = (h?: Partial<Host>): HostInput => ({
  id: h?.id ?? null,
  name: h?.name ?? '',
  group: h?.group ?? '',
  address: h?.address ?? '',
  port: h?.port ?? 22,
  user: h?.user ?? '',
  password: null,
  key: h?.key ?? null,
  jump: h?.jump ?? null,
  startup: h?.startup ?? '',
  favorite: h?.favorite ?? false,
})
/** The folder a thing is filed under. SSH hosts keep it in the synced vault; a panel's things keep it on this
 *  computer, since they live on the panel and come and go. Empty means no folder. */
const thingFolder = (x: Thing, folders: Record<string, string>) =>
  x.kind === 'host' ? x.host.group : (folders[`${x.panel.id}:${x.key}`] ?? '')
const setFolder = async (x: Thing, name: string) => {
  const g = name.trim()
  if (x.kind === 'host') {
    await change('host_save', { host: { ...asInput(x.host), group: g } })
  } else {
    const key = `${x.panel.id}:${x.key}`
    const folders = { ...getLocal().folders }
    if (g) folders[key] = g
    else delete folders[key]
    setLocal({ folders })
  }
}
/** `user@host:port` or `ssh user@host -p port`, also with an IPv6 address in brackets. */
export function parseTarget(s: string): { user: string; address: string; port: number } | null {
  const p = /\s-p\s*(\d{1,5})(?=\s|$)/.exec(s)
  const m = /^(?:ssh\s+)?(?:ssh:\/\/)?(?:([^@\s]+)@)?(\[[0-9a-f:.]+\]|[^\s:/@]+)(?::(\d{1,5}))?\/?$/i.exec(
    (p ? s.replace(p[0], '') : s).trim(),
  )
  if (!m) return null
  const port = Number(p?.[1] ?? m[3] ?? 22)
  if (port < 1 || port > 65535) return null
  return { user: m[1] ?? '', address: m[2]!.replace(/^\[|\]$/g, ''), port }
}
type Filter = 'all' | Kind
const kinds: [Kind, () => string][] = [
  ['host', () => 'SSH'],
  ['server', () => t('Servers')],
  ['site', () => t('Websites')],
  ['vm', () => t('Virtual machines')],
]
/** Everything in one place: SSH hosts, and the servers, websites and machines of the panels. */
export function Hosts() {
  const narrow = useNarrow()
  const s = saved.use()
  const o = overviews.use()
  const all = useThings()
  const l = useLocal()
  const [query, setQuery] = useState('')
  const [only, setOnly] = useState<Filter>('all')
  const [edit, setEdit] = useState<Partial<Host> | null>(null)
  const [moving, setMoving] = useState<Thing[]>([])
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set())
  const area = useRef<HTMLDivElement>(null)
  const open = tabs.use().current === null
  // Fresh while somebody looks at it, quiet otherwise
  useEffect(() => {
    if (!open) return
    const read = () => {
      if (!document.hidden) for (const p of saved.get().panels) void loadPanel(p.id)
    }
    read()
    const timer = setInterval(read, 10_000)
    return () => clearInterval(timer)
  }, [open, s.panels.length])
  const q = query.trim().toLowerCase()
  const has = kinds.filter(([k]) => all.some((x) => x.kind === k))
  const filter = has.some(([k]) => k === only) ? only : 'all'
  const shown = all.filter(
    (x) =>
      (filter === 'all' || x.kind === filter) &&
      (!q ||
        `${x.name} ${x.sub} ${x.kind === 'host' ? x.host.group : x.panel.name}`.toLowerCase().includes(q)),
  )
  // Only what can be seen, so nothing hidden is stopped or deleted.
  const chosen = shown.filter((x) => picked.has(x.key))
  const some = chosen.length > 0
  useEffect(() => {
    if (!open) return
    const key = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement
      if (document.querySelector('[role=dialog], [role=alertdialog], [role=menu]')) return
      const typing = el instanceof HTMLInputElement && el.value !== ''
      if (e.key === 'Escape' && some) setPicked(new Set())
      else if ((e.ctrlKey || e.metaKey) && e.key === 'a' && !typing) {
        e.preventDefault()
        setPicked(
          new Set(
            [...document.querySelectorAll<HTMLElement>('[data-scroll] [data-thing]')].map(
              (c) => c.dataset.thing!,
            ),
          ),
        )
      }
    }
    addEventListener('keydown', key)
    return () => removeEventListener('keydown', key)
  }, [open, some])
  const quick = q.includes('@') || q.startsWith('ssh') ? parseTarget(query) : null
  const hosts = shown.filter((x) => x.kind === 'host')
  const favorites = hosts.filter((x) => x.host.favorite)
  const folderOf = (x: Thing) => thingFolder(x, l.folders)
  // Everything with a folder, SSH host or Airlink thing, so a folder can hold both.
  const filed = shown.filter((x) => folderOf(x) && !(x.kind === 'host' && x.host.favorite))
  const named = [...new Set(filed.map(folderOf))].sort((a, b) => a.localeCompare(b))
  const unfiledHosts = hosts
    .filter((x) => !x.host.group && !x.host.favorite)
    .sort((a, b) => a.name.localeCompare(b.name))
  const byName = (a: Thing, b: Thing) => a.name.localeCompare(b.name)
  const cards = (list: Thing[]) => (
    <div className="grid grid-cols-[repeat(auto-fill,minmax(min(330px,100%),1fr))] gap-3">
      {list.map((x) => (
        <Card
          key={x.key}
          x={x}
          edit={setEdit}
          move={setMoving}
          chosen={chosen}
          toggle={() => {
            const next = new Set(picked)
            if (!next.delete(x.key)) next.add(x.key)
            setPicked(next)
          }}
        />
      ))}
    </div>
  )
  const connect = async () => {
    if (!quick) return
    const old = s.hosts.find(
      (h) => !h.link && h.address === quick.address && h.port === quick.port && h.user === quick.user,
    )
    if (old) return shell(old)
    if (!quick.user) return setEdit(quick)
    const id = await change<string>('host_save', { host: asInput(quick) })
    setQuery('')
    shell(saved.get().hosts.find((h) => h.id === id)!)
  }
  const empty = !s.hosts.some((h) => !h.link) && !s.panels.length
  const [openssh, setOpenssh] = useState(false)
  useEffect(() => {
    if (empty) setLocal({ setup: true })
    if (empty && !isPhone) void call<boolean>('openssh_there').then(setOpenssh, () => {})
  }, [empty])
  return (
    <>
      <PageHeader
        icon={<Tile />}
        title={t('Hosts')}
        actions={
          <>
            {!isPhone && (
              <Button icon={<SquareTerminal className="size-4" />} onClick={() => localShell()}>
                {t('Local terminal')}
              </Button>
            )}
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setEdit({})}>
              {t('Add')}
            </Button>
          </>
        }
      />
      <form
        className="relative mb-4 flex gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          if (quick) void connect()
          else if (shown.length === 1) shown[0]!.ways[0].run(false)
        }}
      >
        <Search
          aria-hidden
          className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-dim"
        />
        <Input
          autoFocus={!isPhone}
          aria-label={t('Search or connect')}
          placeholder={t('Search, or connect with user@address')}
          className="ps-9!"
          spellCheck={false}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {quick && (
          <Button type="submit" variant="primary">
            {t('Connect')}
          </Button>
        )}
      </form>
      {has.length > 1 && (
        <div className="mb-6">
          <Segmented
            label={t('Show')}
            value={filter}
            onChange={setOnly}
            options={[
              { value: 'all' as Filter, label: t('All') },
              ...has.map(([value, label]) => ({
                value: value as Filter,
                label: narrow && value === 'vm' ? 'VMs' : label(),
              })),
            ]}
          />
        </div>
      )}
      {empty || l.setup ? (
        <Welcome add={() => setEdit({})} openssh={openssh} empty={empty} />
      ) : (
        <div ref={area} className={clsx('grid gap-7', some && 'pb-20')}>
          <Frame area={area} selected={picked} select={setPicked} />
          {favorites.length > 0 && <Group title={t('Favorites')}>{cards(favorites)}</Group>}
          {named.map((g) => (
            <Group key={g} title={g}>
              {cards(filed.filter((x) => folderOf(x) === g).sort(byName))}
            </Group>
          ))}
          {unfiledHosts.length > 0 && <Group title={t('SSH hosts')}>{cards(unfiledHosts)}</Group>}
          {(filter === 'all' || filter !== 'host') &&
            s.panels.map((p) => {
              // Only what is not already in a folder; filed things show above, mixed with the rest.
              const mine = shown.filter((x) => x.kind !== 'host' && x.panel.id === p.id && !folderOf(x))
              const state = o[p.id]
              if (!mine.length && (q || filter !== 'all') && !state?.error) return null
              return (
                <section key={p.id} aria-label={p.name || 'Airlink'} className="grid gap-5">
                  <PanelHead p={p} />
                  {!state?.data && !state?.error && <Skeleton rows={2} />}
                  {state?.data && !mine.length && !q && (
                    <p className="text-dim">
                      {t('Servers, websites and virtual machines of your account appear here.')}
                    </p>
                  )}
                  {kinds.slice(1).map(([k, label]) => {
                    const list = mine.filter((x) => x.kind === k)
                    return (
                      list.length > 0 && (
                        <Group key={k} title={label()}>
                          {cards(list)}
                        </Group>
                      )
                    )
                  })}
                </section>
              )
            })}
          {!shown.length && !quick && q && <EmptyState title={t('Nothing found')} />}
        </div>
      )}
      {some && <Chosen list={chosen} move={setMoving} clear={() => setPicked(new Set())} />}
      {edit && <HostDialog host={edit} close={() => setEdit(null)} />}
      {moving.length > 0 && (
        <MoveDialog
          list={moving}
          folders={[
            ...new Set([...s.hosts.map((h) => h.group), ...Object.values(l.folders)].filter(Boolean)),
          ].sort((a, b) => a.localeCompare(b))}
          close={() => setMoving([])}
        />
      )}
    </>
  )
}
/** The first start: every way to get something in here, so nobody has to look for it in the settings. */
function Welcome({ add, openssh, empty }: { add: () => void; openssh: boolean; empty: boolean }) {
  const s = saved.use()
  const ways = [
    {
      icon: <Logo className="h-4" />,
      title: t('Connect an Airlink panel'),
      hint: t('Shows all servers, websites and virtual machines of your account here.'),
      run: () => connecting.set({}),
      done: s.panels.length > 0,
    },
    {
      icon: <SquareTerminal />,
      title: t('Add an SSH host'),
      hint: t('With an address, a user and a password or key.'),
      run: add,
      done: s.hosts.some((h) => !h.link),
    },
    openssh && {
      icon: <Import />,
      title: t('Import from OpenSSH'),
      hint: t('Reads your ~/.ssh/config.'),
      run: importSsh,
    },
    isPhone && {
      icon: <QrCode />,
      title: t('Scan a QR code'),
      hint: t('From your computer, or from somebody who shares with you.'),
      run: scan,
    },
    {
      icon: <KeySquare />,
      title: t('Enter a code'),
      hint: t('Connects another device of yours, or opens what somebody shares with you.'),
      run: () => code.set(''),
      done: s.devices.length > 0,
    },
    {
      icon: <ShieldCheck />,
      title: t('Set a master password'),
      hint: t('Optional. The app then asks for it at every start.'),
      run: () => goPage('settings'),
      done: s.masterPassword,
    },
  ].filter((x) => !!x)
  return (
    <section className="mx-auto grid max-w-2xl gap-5 py-6">
      <div>
        <h2 className="text-lg font-semibold">{t('Welcome to Airlink')}</h2>
        <p className="text-dim">
          {t('How do you want to start? Do as much as you like, the rest is in the settings later.')}
        </p>
      </div>
      <div className="panel rows overflow-hidden">
        {ways.map((w) => (
          <button
            key={w.title}
            type="button"
            className="flex w-full items-center gap-4 px-5 py-4 text-start hover:bg-raise"
            onClick={() => void Promise.resolve(w.run()).catch(toastError)}
          >
            <span className="grid size-10 flex-none place-items-center rounded-lg bg-raise [&>svg]:size-5">
              {w.icon}
            </span>
            <span className="min-w-0 flex-1">
              <span className="block font-medium">{w.title}</span>
              <span className="block text-sm text-dim">{w.hint}</span>
            </span>
            {'done' in w && w.done ? (
              <Check aria-label={t('Done')} className="size-5 flex-none text-ok" />
            ) : (
              <ChevronRight className="size-4 flex-none text-dim rtl:rotate-180" />
            )}
          </button>
        ))}
      </div>
      <Button
        variant="primary"
        className="justify-self-end"
        disabled={empty}
        onClick={() => setLocal({ setup: false })}
      >
        {t('Get started')}
      </Button>
    </section>
  )
}
export const Group = ({ title, children }: { title: string; children: React.ReactNode }) => (
  <section>
    <h2 className="mb-2.5 text-sm text-dim">{title}</h2>
    {children}
  </section>
)
function PanelHead({ p }: { p: Panel }) {
  const o = overviews.use()[p.id]
  const out = codeOf(o?.error) === 'invalid_api_key'
  return (
    <>
      <header className="-mb-1 flex items-center gap-1 border-t pt-4">
        <Logo className="me-2 h-4 flex-none" />
        <h2 className="min-w-0 flex-1 truncate font-medium">
          {p.name || 'Airlink'}
          <span className="ms-2 text-sm font-normal text-dim max-sm:ms-0 max-sm:block max-sm:truncate">
            {p.user} · {new URL(p.url).host}
          </span>
        </h2>
        <IconButton
          size="sm"
          label={t('Refresh')}
          icon={<RotateCw className={o?.busy ? 'size-4 animate-spin' : 'size-4'} />}
          onClick={() => loadPanel(p.id)}
        />
        <Menu
          items={[
            { label: t('Open in the browser'), onClick: () => void inPanel(p, '/') },
            '-',
            {
              label: t('Disconnect panel'),
              danger: true,
              onClick: async () => {
                const ok = await confirm({
                  title: t('Disconnect {name}?', { name: p.name || 'Airlink' }),
                  body: t('The access of this computer is deleted. Your servers stay as they are.'),
                  action: t('Disconnect'),
                  danger: true,
                })
                if (ok) await change('delete', { kind: 'panel', id: p.id })
              },
            },
          ]}
        />
      </header>
      {!!o?.error && (
        <Note
          kind="bad"
          actions={
            <Button size="sm" onClick={() => (out ? connecting.set({ url: p.url }) : loadPanel(p.id))}>
              {out ? t('Connect again') : t('Try again')}
            </Button>
          }
        >
          {errorText(o.error)}
        </Note>
      )}
    </>
  )
}
const machineState = (v: Vm) =>
  v.suspended ? 'suspended' : !v.node.online ? 'unknown' : v.status === 'ready' ? v.state : v.status
/** What can be done with several things at once. Actions that fit none of them are left out. */
function bulk(list: Thing[], move: (l: Thing[]) => void): MenuItem[] {
  const n = list.length
  const machines = list.flatMap((x) =>
    x.kind === 'host'
      ? []
      : [
          {
            panel: x.panel.id,
            id: x.key,
            name: x.name,
            vm: x.kind === 'vm',
            on: isOn(x.kind === 'vm' ? x.vm.state : x.server.status),
          },
        ],
  )
  const power = (on: boolean, action: string) => {
    const l = machines.filter((m) => m.on === on).map(({ on: _, ...m }) => m)
    return { l, run: () => powerAll(l, action) }
  }
  const [start, stop, restart] = [power(false, 'start'), power(true, 'stop'), power(true, 'restart')]
  const hosts = list.filter((x) => x.kind === 'host')
  const all = [
    {
      label: t('Open'),
      icon: <SquareTerminal />,
      onClick: async () => {
        for (const x of list) await x.ways[0].run(false)
      },
    },
    start.l.length > 0 && { label: t('Start'), icon: <Play />, onClick: () => void start.run() },
    restart.l.length > 0 && {
      label: t('Restart'),
      icon: <RotateCw />,
      onClick: async () => {
        const title = t('Restart {n, plural, one {# server} other {# servers}}?', { n: restart.l.length })
        if (await confirm({ title, body: names(restart.l), action: t('Restart') })) await restart.run()
      },
    },
    stop.l.length > 0 && {
      label: t('Stop'),
      icon: <Square />,
      onClick: async () => {
        const title = t('Stop {n, plural, one {# server} other {# servers}}?', { n: stop.l.length })
        if (await confirm({ title, body: names(stop.l), action: t('Stop'), danger: true })) await stop.run()
      },
    },
    { label: t('Move to folder'), icon: <FolderInput />, onClick: () => move(list) },
    // Servers of a panel are only deleted there.
    hosts.length === n && {
      label: t('Delete'),
      icon: <Trash2 />,
      danger: true,
      onClick: async () => {
        const ok = await confirm({
          title: t('Delete {n, plural, one {# host} other {# hosts}}?', { n }),
          body: `${names(hosts)}. ${t('Their saved passwords and port forwards are deleted as well.')}`,
          action: t('Delete'),
          danger: true,
        })
        if (ok) for (const x of hosts) await change('delete', { kind: 'host', id: x.key })
      },
    },
  ]
  return all.filter((x) => !!x)
}
const names = (l: { name: string }[]) =>
  l
    .slice(0, 6)
    .map((x) => x.name)
    .join(', ') + (l.length > 6 ? ' …' : '')
/** Stays at the bottom while something is selected. */
function Chosen({ list, move, clear }: { list: Thing[]; move: (l: Thing[]) => void; clear: () => void }) {
  return (
    <div data-bar className="pointer-events-none sticky bottom-4 z-20 flex justify-center">
      <div
        role="toolbar"
        aria-label={t('{n} selected', { n: list.length })}
        className="rise pointer-events-auto flex max-w-full flex-wrap items-center gap-1 rounded-xl border bg-panel p-1.5 shadow-float"
      >
        <span className="px-2.5 text-sm font-medium" aria-live="polite">
          {t('{n} selected', { n: list.length })}
        </span>
        {bulk(list, move).map((x) => (
          <button
            key={String(x.label)}
            type="button"
            onClick={x.onClick}
            className={clsx(
              'flex h-8 items-center gap-2 rounded-md px-2.5 text-sm hover:bg-raise [&>svg]:size-4',
              x.danger && 'text-bad',
            )}
          >
            {x.icon}
            {x.label}
          </button>
        ))}
        <IconButton size="sm" label={t('Clear selection')} icon={<X className="size-4" />} onClick={clear} />
      </div>
    </div>
  )
}
function Card({
  x,
  edit,
  move,
  chosen,
  toggle,
}: {
  x: Thing
  edit: (h: Partial<Host>) => void
  move: (l: Thing[]) => void
  chosen: Thing[]
  toggle: () => void
}) {
  const on = chosen.includes(x)
  // Files dropped on a server go into its folder. For the others, waiting opens their files.
  const narrow = useNarrow()
  const allMc = mcServers.use()
  const mc = x.kind === 'server' ? allMc.find((s) => s.panel === x.panel.id && s.id === x.key) : undefined
  const folders = useLocal().folders
  const inFolder = thingFolder(x, folders)
  const moveItem: MenuItem = {
    label: inFolder ? t('Move to another folder') : t('Move to folder'),
    icon: <FolderInput />,
    onClick: () => move([x]),
  }
  const target = x.kind === 'server' || x.kind === 'site' ? { place: x.place!, dir: '/' } : null
  const ref = useDrop({ into: () => target, rest: () => x.ways[1].run(false) })
  const state =
    x.kind === 'host'
      ? null
      : x.kind === 'vm'
        ? machineState(x.vm)
        : x.server.node.online
          ? x.server.status
          : 'unknown'
  // On a phone, a selection that has begun goes on with a tap.
  const run = (e: React.MouseEvent) => {
    if (e.ctrlKey || e.metaKey || e.shiftKey || (isPhone && chosen.length)) toggle()
    else void x.ways[0].run(false)
  }
  const ways: MenuItem[] = [
    ...x.ways.map((w) => ({
      label: w.label,
      icon: w.icon,
      onClick: () => void w.run(false),
    })),
    ...(narrow && x.kind !== 'host'
      ? powerItems(x.panel.id, x.key, x.kind === 'vm' ? x.vm.state : x.server.status, x.kind === 'vm')
      : []),
  ]
  const single: (MenuItem | '-')[] =
    x.kind === 'host'
      ? [...ways, '-', moveItem, ...hostItems(x.host, edit)]
      : x.kind === 'vm'
        ? [
            ...ways,
            moveItem,
            {
              label: t('Screen'),
              icon: <MonitorPlay />,
              onClick: () => void screen(x.panel.id, x.vm),
            },
            {
              label: t('Terminal'),
              icon: <SquareTerminal />,
              onClick: () => void vmShell(x.panel.id, x.vm),
            },
            {
              label: t('Serial console'),
              icon: <SquareCode />,
              onClick: () => void serial(x.panel.id, x.vm),
            },
            {
              label: t('Share'),
              icon: <Share2 />,
              onClick: async () => {
                const id = await machine(x.panel.id, x.key)
                sharing.set(saved.get().hosts.find((h) => h.id === id) ?? null)
              },
            },
            '-',
            {
              label: t('Open in the browser'),
              icon: <ExternalLink />,
              onClick: () => void inPanel(x.panel, `/vms/${x.key}`),
            },
          ]
        : [
            ...ways,
            ...(mc
              ? [
                  {
                    label: t('Connect with Minecraft'),
                    icon: <Gamepad2 />,
                    onClick: () => void connectMc(mc.panel, mc.id, mc.name),
                  },
                ]
              : []),
            moveItem,
            '-',
            {
              label: t('Open in the browser'),
              icon: <ExternalLink />,
              onClick: () => void inPanel(x.panel, `/servers/${x.server.shortId}`),
            },
          ]
  const items: (MenuItem | '-')[] =
    on && chosen.length > 1
      ? bulk(chosen, move)
      : [...single, '-', { label: on ? t('Deselect') : t('Select'), onClick: toggle }]
  return (
    <ContextMenu items={items}>
      <div
        ref={ref}
        data-thing={x.key}
        data-on={on || undefined}
        className="panel card group flex items-center gap-3 p-3 hover:border-edge"
        onPointerDown={(e) => carry(e, () => loadOf(x, chosen))}
      >
        <button
          type="button"
          aria-pressed={chosen.length ? on : undefined}
          className="flex min-w-0 flex-1 items-center gap-3 text-start"
          onClick={run}
        >
          <ThingIcon x={x} big />
          <span className="min-w-0">
            <span className="flex items-center gap-1.5 font-medium">
              <span className="truncate">{x.name}</span>
              {x.kind === 'host' && x.host.favorite && (
                <Star aria-label={t('Favorite')} className="size-3.5 flex-none fill-current text-dim" />
              )}
            </span>
            <span className="block truncate text-sm text-dim">{x.sub}</span>
            {state && <Badge tone={stateOf(state)[0]}>{stateOf(state)[1]}</Badge>}
          </span>
        </button>
        <span className="flex flex-none items-center">
          {x.kind !== 'host' && !narrow && (
            <Power
              panel={x.panel.id}
              id={x.key}
              state={x.kind === 'vm' ? x.vm.state : x.server.status}
              vm={x.kind === 'vm'}
            />
          )}
          <IconButton
            size="sm"
            label={t('Open files')}
            icon={<Folder className="size-4" />}
            onClick={() => x.ways[1].run(false)}
          />
          <Menu items={items} />
        </span>
      </div>
    </ContextMenu>
  )
}
const hostItems = (h: Host, edit: (h: Partial<Host>) => void): (MenuItem | '-')[] => [
  { label: t('Edit'), onClick: () => edit(h) },
  {
    label: h.favorite ? t('Remove from favorites') : t('Add to favorites'),
    onClick: () => void change('host_save', { host: { ...asInput(h), favorite: !h.favorite } }),
  },
  {
    label: t('Duplicate'),
    onClick: () => edit({ ...h, id: undefined, name: t('{name} copy', { name: hostName(h) }) }),
  },
  { label: t('Share'), onClick: () => sharing.set(h) },
  { label: t('Disconnect'), onClick: () => void call('host_close', { id: h.id }) },
  '-',
  {
    label: t('Delete'),
    danger: true,
    onClick: async () => {
      const ok = await confirm({
        title: t('Delete {name}?', { name: hostName(h) }),
        body: t('Its saved password and port forwards are deleted as well.'),
        action: t('Delete'),
        danger: true,
      })
      if (ok) await change('delete', { kind: 'host', id: h.id })
    },
  },
]
export function HostDialog({ host, close }: { host: Partial<Host>; close: () => void }) {
  const s = saved.use()
  const [v, setV] = useState(() => asInput(host))
  const [password, setPassword] = useState('')
  const [forget, setForget] = useState(false)
  const [more, setMore] = useState(!!(host.jump || host.startup || host.key))
  const set = (p: Partial<HostInput>) => setV({ ...v, ...p })
  const groups = [...new Set(s.hosts.map((h) => h.group).filter(Boolean))]
  return (
    <Dialog open onClose={close} title={host.id ? t('Edit host') : t('New host')}>
      <Form
        submit={t('Save')}
        cancel={close}
        onSubmit={async () => {
          const host = { ...v, password: password || (forget ? '' : null) }
          await change('host_save', { host })
          close()
        }}
      >
        <div className="grid grid-cols-[1fr_96px] gap-3">
          <Field label={t('Address')}>
            <Input
              autoFocus
              required
              spellCheck={false}
              value={v.address}
              onChange={(e) => set({ address: e.target.value })}
              onBlur={() => {
                const x =
                  /[@:]/.test(v.address) && !/^[0-9a-f:]+$/i.test(v.address) ? parseTarget(v.address) : null
                if (x) set({ address: x.address, port: x.port, user: x.user || v.user })
              }}
            />
          </Field>
          <Field label={t('Port')}>
            <Input
              type="number"
              required
              min={1}
              max={65535}
              value={v.port}
              onChange={(e) => set({ port: Number(e.target.value) })}
            />
          </Field>
        </div>
        <Field label={t('User')}>
          <Input
            required
            spellCheck={false}
            autoComplete="off"
            value={v.user}
            onChange={(e) => set({ user: e.target.value })}
          />
        </Field>
        <Field
          label={t('Password')}
          hint={
            host.hasPassword
              ? t('A password is saved. Leave this empty to keep it.')
              : t('Empty: you are asked when connecting.')
          }
        >
          <PasswordInput autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)} />
        </Field>
        {host.hasPassword && !password && (
          <Checkbox
            label={t('Forget the saved password')}
            checked={forget}
            onChange={(e) => setForget(e.target.checked)}
          />
        )}
        <div className="grid grid-cols-2 gap-3">
          <Field label={t('Name')}>
            <Input value={v.name} placeholder={v.address} onChange={(e) => set({ name: e.target.value })} />
          </Field>
          <Field label={t('Group')}>
            <Input list="groups" value={v.group} onChange={(e) => set({ group: e.target.value })} />
          </Field>
        </div>
        <datalist id="groups">
          {groups.map((g) => (
            <option key={g} value={g} />
          ))}
        </datalist>
        {more ? (
          <>
            <Field label={t('Key')}>
              <Select
                value={v.key ?? ''}
                onChange={(e) => set({ key: e.target.value || null })}
                options={[
                  { value: '', label: t('None, or from the SSH agent') },
                  ...s.keys.map((k) => ({ value: k.id, label: k.name })),
                ]}
              />
            </Field>
            <Field label={t('Connect through')} hint={t('Another host that can reach this one')}>
              <Select
                value={v.jump ?? ''}
                onChange={(e) => set({ jump: e.target.value || null })}
                options={[
                  { value: '', label: t('Directly') },
                  ...s.hosts.filter((h) => h.id !== v.id).map((h) => ({ value: h.id, label: hostName(h) })),
                ]}
              />
            </Field>
            <Field label={t('Run after connecting')}>
              <Textarea
                rows={2}
                spellCheck={false}
                className="font-mono"
                value={v.startup}
                onChange={(e) => set({ startup: e.target.value })}
              />
            </Field>
          </>
        ) : (
          <button type="button" className="link justify-self-start text-sm" onClick={() => setMore(true)}>
            {t('Advanced')}
          </button>
        )}
      </Form>
    </Dialog>
  )
}
/** Puts a host or a panel's thing into a folder, or takes it out. Folders can hold both kinds together. */
function MoveDialog({ list, folders, close }: { list: Thing[]; folders: string[]; close: () => void }) {
  const [name, setName] = useState(() => {
    const now = new Set(list.map((x) => thingFolder(x, getLocal().folders)))
    return now.size === 1 ? [...now][0]! : ''
  })
  return (
    <Dialog open onClose={close} title={t('Move to folder')} description={names(list)}>
      <Form
        submit={t('Move')}
        cancel={close}
        onSubmit={async () => {
          for (const x of list) await setFolder(x, name)
          close()
        }}
      >
        <Field label={t('Folder')} hint={t('Type a new name or pick one. Empty takes it out of its folder.')}>
          <Input autoFocus list="folder-names" value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <datalist id="folder-names">
          {folders.map((g) => (
            <option key={g} value={g} />
          ))}
        </datalist>
      </Form>
    </Dialog>
  )
}
