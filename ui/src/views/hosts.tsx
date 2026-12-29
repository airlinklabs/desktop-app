import { Folder, Plus, Search, Server, SquareTerminal, Star } from 'lucide-react'
import { useState } from 'react'
import { change, hostName, saved } from '../lib/core.ts'
import { useDrop } from '../lib/drag.ts'
import { call, type Host, type HostInput } from '../lib/ipc.ts'
import { files, localShell, shell } from '../lib/open.ts'
import { ago } from '../panel/lib/format.ts'
import { t } from '../panel/lib/i18n.ts'
import {
  Button,
  Checkbox,
  ContextMenu,
  confirm,
  Dialog,
  EmptyState,
  Field,
  Form,
  IconButton,
  Input,
  Menu,
  type MenuItem,
  PageHeader,
  PasswordInput,
  Select,
  Textarea,
  toast,
  useAction,
} from '../panel/ui/core.tsx'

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
export function Hosts() {
  const s = saved.use()
  const [query, setQuery] = useState('')
  const [edit, setEdit] = useState<Partial<Host> | null>(null)
  const own = s.hosts.filter((h) => !h.link)
  const q = query.trim().toLowerCase()
  const shown = own.filter(
    (h) => !q || `${h.name} ${h.user}@${h.address} ${h.group}`.toLowerCase().includes(q),
  )
  const quick = q.includes('@') || q.startsWith('ssh') ? parseTarget(query) : null
  const groups = [...new Set(shown.map((h) => h.group))].sort((a, b) =>
    a && b ? a.localeCompare(b) : a ? -1 : 1,
  )
  const favorites = shown.filter((h) => h.favorite)
  const recent = own
    .filter((h) => h.used && !h.favorite)
    .sort((a, b) => b.used - a.used)
    .slice(0, 4)
  const take = useAction(async () => {
    const n = await change<number>('openssh_import', {})
    toast(
      n
        ? t('{n, plural, one {# host} other {# hosts}} imported', { n })
        : t('There is nothing new to import.'),
    )
  })
  const cards = (list: Host[]) => (
    <div className="grid grid-cols-[repeat(auto-fill,minmax(250px,1fr))] gap-3">
      {list.map((h) => (
        <Card key={h.id} h={h} edit={setEdit} />
      ))}
    </div>
  )
  const connect = async () => {
    if (!quick) return
    const old = own.find((h) => h.address === quick.address && h.port === quick.port && h.user === quick.user)
    if (old) return shell(old)
    if (!quick.user) return setEdit(quick)
    const id = await change<string>('host_save', { host: asInput(quick) })
    setQuery('')
    shell(saved.get().hosts.find((h) => h.id === id)!)
  }
  return (
    <>
      <PageHeader
        title={t('Hosts')}
        actions={
          <>
            <Button icon={<SquareTerminal className="size-4" />} onClick={localShell}>
              {t('Local terminal')}
            </Button>
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setEdit({})}>
              {t('New host')}
            </Button>
            <Menu items={[{ label: t('Import from OpenSSH'), onClick: () => void take.run() }]} />
          </>
        }
      />
      <form
        className="relative mb-6 flex gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          if (quick) void connect()
          else if (shown.length === 1) shell(shown[0]!)
        }}
      >
        <Search
          aria-hidden
          className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-dim"
        />
        <Input
          autoFocus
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
      {!own.length ? (
        <EmptyState
          title={t('No hosts yet')}
          hint={t('Add a server, or connect an Airlink panel to reach everything there.')}
          action={
            <>
              <Button variant="primary" onClick={() => setEdit({})}>
                {t('New host')}
              </Button>
              <Button busy={take.busy} onClick={() => take.run()}>
                {t('Import from OpenSSH')}
              </Button>
            </>
          }
        />
      ) : (
        <div className="grid gap-7">
          {favorites.length > 0 && <Group title={t('Favorites')}>{cards(favorites)}</Group>}
          {!q && recent.length > 1 && own.length > 6 && <Group title={t('Recent')}>{cards(recent)}</Group>}
          {groups.map((g) => {
            const list = shown
              .filter((h) => h.group === g && !h.favorite)
              .sort((a, b) => hostName(a).localeCompare(hostName(b)))
            return (
              list.length > 0 && (
                <Group
                  key={g}
                  title={g || (groups.length > 1 || favorites.length ? t('Other hosts') : t('All hosts'))}
                >
                  {cards(list)}
                </Group>
              )
            )
          })}
          {!shown.length && !quick && <EmptyState title={t('Nothing found')} />}
        </div>
      )}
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
function Card({ h, edit }: { h: Host; edit: (h: Partial<Host>) => void }) {
  const place = { kind: 'host', id: h.id } as const
  const ref = useDrop({ into: () => null, rest: () => files(place) })
  const items: (MenuItem | '-')[] = [
    { label: t('Open terminal'), onClick: () => shell(h) },
    { label: t('Open files'), onClick: () => files(place) },
    '-',
    { label: t('Edit'), onClick: () => edit(h) },
    {
      label: h.favorite ? t('Remove from favorites') : t('Add to favorites'),
      onClick: () => void change('host_save', { host: { ...asInput(h), favorite: !h.favorite } }),
    },
    {
      label: t('Duplicate'),
      onClick: () => edit({ ...h, id: undefined, name: t('{name} copy', { name: hostName(h) }) }),
    },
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
  return (
    <ContextMenu items={items}>
      <div
        ref={ref}
        className="panel group flex items-center gap-3 p-3 transition-colors hover:border-edge"
        onDoubleClick={() => shell(h)}
      >
        <button
          type="button"
          className="flex min-w-0 flex-1 items-center gap-3 text-start"
          onClick={() => shell(h)}
        >
          <span className="grid size-10 flex-none place-items-center rounded-md bg-raise">
            <Server className="size-5" />
          </span>
          <span className="min-w-0">
            <span className="flex items-center gap-1.5 font-medium">
              <span className="truncate">{hostName(h)}</span>
              {h.favorite && (
                <Star aria-label={t('Favorite')} className="size-3.5 flex-none fill-current text-dim" />
              )}
            </span>
            <span className="block truncate text-sm text-dim">
              {h.user}@{h.address}
              {h.port !== 22 && `:${h.port}`}
            </span>
            {h.used > 0 && <span className="sr-only">{t('used {time}', { time: ago(h.used) })}</span>}
          </span>
        </button>
        <IconButton
          size="sm"
          label={t('Open files')}
          icon={<Folder className="size-4" />}
          onClick={() => files(place)}
        />
        <Menu items={items} />
      </div>
    </ContextMenu>
  )
}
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
