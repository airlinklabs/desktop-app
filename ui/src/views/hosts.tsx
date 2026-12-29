import {
  Download,
  ExternalLink,
  Folder,
  LayoutGrid,
  Plus,
  Server as Rack,
  RotateCw,
  ScanLine,
  Search,
  Share2,
  SquareCode,
  SquareTerminal,
  Star,
  Ticket,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { change, hostName, loadPanel, overviews, saved } from '../lib/core.ts'
import { carry } from '../lib/dock.ts'
import { useDrop } from '../lib/drag.ts'
import { call, codeOf, type Host, type HostInput, type Panel, type Vm } from '../lib/ipc.ts'
import { code, connecting } from '../lib/links.ts'
import { inPanel, localShell, machine, serial, shell } from '../lib/open.ts'
import { isPhone, useNarrow } from '../lib/phone.ts'
import { stateOf } from '../lib/state.ts'
import { tabs } from '../lib/tabs.ts'
import { type Kind, loadOf, type Thing, ThingIcon, useThings } from '../lib/things.tsx'
import { t } from '../panel/lib/i18n.ts'
import {
  Badge,
  Button,
  Checkbox,
  ContextMenu,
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
  toast,
  toastError,
} from '../panel/ui/core.tsx'
import { Power, powerItems } from '../panes/console.tsx'
import { scan, sharing } from './codes.tsx'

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
  const [query, setQuery] = useState('')
  const [only, setOnly] = useState<Filter>('all')
  const [edit, setEdit] = useState<Partial<Host> | null>(null)
  const [add, setAdd] = useState(false)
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
  const quick = q.includes('@') || q.startsWith('ssh') ? parseTarget(query) : null
  const hosts = shown.filter((x) => x.kind === 'host')
  const favorites = hosts.filter((x) => x.host.favorite)
  const groups = [...new Set(hosts.map((x) => x.host.group))].sort((a, b) =>
    a && b ? a.localeCompare(b) : a ? -1 : 1,
  )
  const cards = (list: Thing[]) => (
    <div className="grid grid-cols-[repeat(auto-fill,minmax(min(330px,100%),1fr))] gap-3">
      {list.map((x) => (
        <Card key={x.key} x={x} edit={setEdit} />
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
  return (
    <>
      <PageHeader
        title={t('Hosts')}
        actions={
          <>
            {!isPhone && (
              <Button icon={<SquareTerminal className="size-4" />} onClick={() => localShell()}>
                {t('Local terminal')}
              </Button>
            )}
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setAdd(true)}>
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
      {empty ? (
        <EmptyState
          title={t('Nothing here yet')}
          hint={t('Add an SSH host, or connect an Airlink panel to reach everything there.')}
          action={
            <Button variant="primary" onClick={() => setAdd(true)}>
              {t('Add')}
            </Button>
          }
        />
      ) : (
        <div className="grid gap-7">
          {favorites.length > 0 && <Group title={t('Favorites')}>{cards(favorites)}</Group>}
          {groups.map((g) => {
            const list = hosts
              .filter((x) => x.host.group === g && !x.host.favorite)
              .sort((a, b) => a.name.localeCompare(b.name))
            return (
              list.length > 0 && (
                <Group key={g} title={g || t('SSH hosts')}>
                  {cards(list)}
                </Group>
              )
            )
          })}
          {(filter === 'all' || filter !== 'host') &&
            s.panels.map((p) => {
              const mine = shown.filter((x) => x.kind !== 'host' && x.panel.id === p.id)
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
      {add && <Add close={() => setAdd(false)} edit={setEdit} />}
      {edit && <HostDialog host={edit} close={() => setEdit(null)} />}
    </>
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
/** What can be added. Things of a panel are created there and then appear here by themselves. */
function Add({ close, edit }: { close: () => void; edit: (h: Partial<Host>) => void }) {
  const { panels } = saved.use()
  const take = async () => {
    const n = await change<number>('openssh_import', {}).catch(toastError)
    if (typeof n !== 'number') return
    toast(
      n
        ? t('{n, plural, one {# host} other {# hosts}} imported', { n })
        : t('There is nothing new to import.'),
    )
  }
  const row = (icon: React.ReactNode, name: string, hint: string, run: () => unknown) => (
    <button
      type="button"
      className="flex items-center gap-3 rounded-lg border p-3 text-start transition-colors hover:border-edge hover:bg-raise"
      onClick={() => {
        close()
        // This dialog gives the focus back to the button that opened it. Whatever opens next has to come after.
        setTimeout(run)
      }}
    >
      <span className="grid size-10 flex-none place-items-center rounded-lg bg-raise [&>svg]:size-5">
        {icon}
      </span>
      <span className="min-w-0">
        <span className="block font-medium">{name}</span>
        <span className="block text-sm text-dim">{hint}</span>
      </span>
    </button>
  )
  return (
    <Dialog open onClose={close} title={t('What do you want to add?')}>
      <div className="grid gap-2">
        {row(<SquareTerminal />, t('SSH host'), t('Any server that you reach with SSH'), () => edit({}))}
        {row(
          <LayoutGrid />,
          t('Airlink panel'),
          t('All of its servers, websites and virtual machines appear by themselves'),
          () => connecting.set({}),
        )}
        {panels.map((p) => (
          <div key={p.id} className="contents">
            {row(
              <Rack />,
              panels.length > 1
                ? t('New server in {name}', { name: p.name || new URL(p.url).host })
                : t('New Airlink server'),
              t('Opens the panel in your browser'),
              () => inPanel(p, '/servers/new'),
            )}
          </div>
        ))}
        {isPhone &&
          row(<ScanLine />, t('Scan a QR code'), t('Another device, or a shared host or terminal'), scan)}
        {row(<Ticket />, t('Enter a code'), t('For a host or terminal that somebody shares with you'), () =>
          code.set(''),
        )}
        {!isPhone &&
          row(
            <Download />,
            t('Import from OpenSSH'),
            t('Hosts from the file ~/.ssh/config of this computer'),
            take,
          )}
      </div>
      <p className={isPhone ? 'hidden' : 'mt-4 text-sm text-dim'}>
        {t('You can also drag a server from the panel in your browser into this window.')}
      </p>
    </Dialog>
  )
}
const machineState = (v: Vm) =>
  v.suspended ? 'suspended' : !v.node.online ? 'unknown' : v.status === 'ready' ? v.state : v.status
function Card({ x, edit }: { x: Thing; edit: (h: Partial<Host>) => void }) {
  // Files dropped on a server go into its folder. For the others, waiting opens their files.
  const narrow = useNarrow()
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
  const run = () => void x.ways[0].run(false)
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
  const items: (MenuItem | '-')[] =
    x.kind === 'host'
      ? [...ways, '-', ...hostItems(x.host, edit)]
      : x.kind === 'vm'
        ? [
            ...ways,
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
            '-',
            {
              label: t('Open in the browser'),
              icon: <ExternalLink />,
              onClick: () => void inPanel(x.panel, `/servers/${x.server.shortId}`),
            },
          ]
  return (
    <ContextMenu items={items}>
      <div
        ref={ref}
        data-thing={x.key}
        className="panel group flex items-center gap-3 p-3 transition-colors hover:border-edge"
        onPointerDown={(e) => carry(e, () => loadOf(x))}
      >
        <button type="button" className="flex min-w-0 flex-1 items-center gap-3 text-start" onClick={run}>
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
  const [more, setMore] = useState(!!(host.jump || host.startup))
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
