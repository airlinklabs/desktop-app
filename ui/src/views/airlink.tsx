import { Channel } from '@tauri-apps/api/core'
import { Boxes, Cpu, ExternalLink, Folder, Globe, Plus, RotateCw, SquareTerminal } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'
import { change, loadPanel, overviews, saved } from '../lib/core.ts'
import { useDrop } from '../lib/drag.ts'
import { call, codeOf, type Panel, type Place, type Server, type Vm } from '../lib/ipc.ts'
import { files, inPanel, serial, serverConsole, vmFiles, vmShell } from '../lib/open.ts'
import { stateOf } from '../lib/state.ts'
import { t } from '../panel/lib/i18n.ts'
import {
  Badge,
  Button,
  Code,
  ContextMenu,
  confirm,
  Dialog,
  EmptyState,
  errorText,
  Field,
  Form,
  IconButton,
  Input,
  Menu,
  type MenuItem,
  Note,
  PageHeader,
  Skeleton,
  toast,
} from '../panel/ui/core.tsx'
import { Power } from '../panes/console.tsx'
import { Group } from './hosts.tsx'

/** Servers, websites and virtual machines of every connected panel. */
export function Airlink({ visible }: { visible: boolean }) {
  const { panels } = saved.use()
  const [add, setAdd] = useState(false)
  // Fresh while somebody looks at it, quiet otherwise
  useEffect(() => {
    if (!visible) return
    const all = () => {
      if (!document.hidden) for (const p of saved.get().panels) void loadPanel(p.id)
    }
    all()
    const timer = setInterval(all, 10_000)
    return () => clearInterval(timer)
  }, [visible, panels.length])
  return (
    <>
      <PageHeader
        title="Airlink"
        actions={
          panels.length > 0 && (
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setAdd(true)}>
              {t('Connect a panel')}
            </Button>
          )
        }
      />
      {panels.length ? (
        <div className="grid gap-10">
          {panels.map((p) => (
            <One key={p.id} p={p} alone={panels.length === 1} again={() => setAdd(true)} />
          ))}
        </div>
      ) : (
        <EmptyState
          title={t('No panel connected')}
          hint={t(
            'Consoles, files and power of your servers and websites without signing in again, and SSH into your virtual machines.',
          )}
          action={
            <Button variant="primary" onClick={() => setAdd(true)}>
              {t('Connect a panel')}
            </Button>
          }
        />
      )}
      {add && <Connect close={() => setAdd(false)} />}
    </>
  )
}
function One({ p, again }: { p: Panel; alone: boolean; again: () => void }) {
  const o = overviews.use()[p.id]
  const servers = o?.data?.servers.filter((s) => s.kind === 'server') ?? []
  const sites = o?.data?.servers.filter((s) => s.kind === 'site') ?? []
  const vms = o?.data?.vms ?? []
  const out = codeOf(o?.error) === 'invalid_api_key'
  return (
    <section aria-label={p.name}>
      <header className="mb-4 flex items-center gap-2 border-b pb-3">
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-lg">{p.name || 'Airlink'}</h2>
          <p className="truncate text-sm text-dim">
            {p.user} · {new URL(p.url).host}
          </p>
        </div>
        <IconButton
          size="sm"
          label={t('Refresh')}
          icon={<RotateCw className={o?.busy ? 'size-4 animate-spin' : 'size-4'} />}
          onClick={() => loadPanel(p.id)}
        />
        <IconButton
          size="sm"
          label={t('Open in the browser')}
          icon={<ExternalLink className="size-4" />}
          onClick={() => inPanel(p, '/')}
        />
        <Menu
          items={[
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
        <div className="mb-4">
          <Note
            kind="bad"
            actions={
              <Button size="sm" onClick={out ? again : () => loadPanel(p.id)}>
                {out ? t('Connect again') : t('Try again')}
              </Button>
            }
          >
            {errorText(o.error)}
          </Note>
        </div>
      )}
      {!o?.data ? (
        !o?.error && <Skeleton />
      ) : servers.length + sites.length + vms.length === 0 ? (
        <EmptyState
          title={t('Nothing here yet')}
          hint={t('Servers, websites and virtual machines of your account appear here.')}
        />
      ) : (
        <div className="grid gap-7">
          {vms.length > 0 && (
            <Group title={t('Virtual machines')}>
              <Grid>
                {vms.map((v) => (
                  <VmCard key={v.id} p={p} v={v} />
                ))}
              </Grid>
            </Group>
          )}
          {servers.length > 0 && (
            <Group title={t('Servers')}>
              <Grid>
                {servers.map((s) => (
                  <ServerCard key={s.id} p={p} s={s} />
                ))}
              </Grid>
            </Group>
          )}
          {sites.length > 0 && (
            <Group title={t('Websites')}>
              <Grid>
                {sites.map((s) => (
                  <ServerCard key={s.id} p={p} s={s} />
                ))}
              </Grid>
            </Group>
          )}
        </div>
      )}
    </section>
  )
}
const Grid = ({ children }: { children: ReactNode }) => (
  <div className="grid grid-cols-[repeat(auto-fill,minmax(310px,1fr))] gap-3">{children}</div>
)
function Card({
  name,
  sub,
  icon,
  state,
  open,
  actions,
  items,
  place,
  rest,
}: {
  name: string
  sub: string
  icon: ReactNode
  state: string
  open: () => void
  actions: ReactNode
  items: (MenuItem | '-' | false)[]
  place?: Place
  rest: () => void
}) {
  // Files dropped on a server go into its folder. Whoever waits gets to choose one.
  const ref = useDrop({ into: () => (place ? { place, dir: '/' } : null), rest })
  const [tone, label] = stateOf(state)
  return (
    <ContextMenu items={items}>
      <div ref={ref} className="panel flex items-center gap-3 p-3 transition-colors hover:border-edge">
        <button type="button" className="flex min-w-0 flex-1 items-center gap-3 text-start" onClick={open}>
          <span className="grid size-10 flex-none place-items-center rounded-md bg-raise [&>svg]:size-5">
            {icon}
          </span>
          <span className="min-w-0">
            <span className="block truncate font-medium">{name}</span>
            <span className="block truncate text-sm text-dim">{sub}</span>
            <Badge tone={tone}>{label}</Badge>
          </span>
        </button>
        <span className="flex flex-none items-center">
          {actions}
          <Menu items={items} />
        </span>
      </div>
    </ContextMenu>
  )
}
function ServerCard({ p, s }: { p: Panel; s: Server }) {
  const place = { kind: 'server', panel: p.id, id: s.id } as const
  const show = () => files(place, '/')
  return (
    <Card
      name={s.name}
      sub={s.site?.host ?? (s.address ? `${s.address.host}:${s.address.port}` : s.image.name)}
      icon={s.kind === 'site' ? <Globe /> : <Boxes />}
      state={s.node.online ? s.status : 'unknown'}
      open={() => serverConsole(p.id, s)}
      place={place}
      rest={show}
      actions={
        <>
          <Power panel={p.id} id={s.id} state={s.status} />
          <IconButton size="sm" label={t('Open files')} icon={<Folder className="size-4" />} onClick={show} />
        </>
      }
      items={[
        { label: t('Open console'), onClick: () => serverConsole(p.id, s) },
        { label: t('Open files'), onClick: show },
        { label: t('Open in the browser'), onClick: () => void inPanel(p, `/servers/${s.shortId}`) },
      ]}
    />
  )
}
function VmCard({ p, v }: { p: Panel; v: Vm }) {
  return (
    <Card
      name={v.name}
      sub={v.host ?? v.addresses[0] ?? v.image ?? v.os}
      icon={<Cpu />}
      state={
        v.suspended ? 'suspended' : !v.node.online ? 'unknown' : v.status === 'ready' ? v.state : v.status
      }
      open={() => vmShell(p.id, v)}
      rest={() => void vmFiles(p.id, v)}
      actions={
        <>
          <Power panel={p.id} id={v.id} state={v.state} vm />
          <IconButton
            size="sm"
            label={t('Open files')}
            icon={<Folder className="size-4" />}
            onClick={() => vmFiles(p.id, v)}
          />
        </>
      }
      items={[
        { label: t('Open terminal'), icon: <SquareTerminal />, onClick: () => void vmShell(p.id, v) },
        { label: t('Open files'), onClick: () => void vmFiles(p.id, v) },
        { label: t('Serial console'), onClick: () => serial(p.id, v) },
        { label: t('Open in the browser'), onClick: () => void inPanel(p, `/vms/${v.id}`) },
      ]}
    />
  )
}
function Connect({ close }: { close: () => void }) {
  const [url, setUrl] = useState(saved.get().panels[0]?.url ?? '')
  const [pin, setPin] = useState<string | null>(null)
  const [code, setCode] = useState<{ code: string; url: string } | null>(null)
  const start = async (trust: string | null) => {
    const ch = new Channel<{ code: string; url: string }>()
    ch.onmessage = setCode
    try {
      const id = await change<string>('link', { url, pin: trust, code: ch })
      void loadPanel(id)
      const p = saved.get().panels.find((x) => x.id === id)
      toast(t('{name} is connected', { name: p?.name || 'Airlink' }))
      close()
    } catch (e) {
      setCode(null)
      if (codeOf(e) === 'panel_certificate' && !trust) return setPin((e as any).params.fingerprint)
      if (codeOf(e) !== 'cancelled') throw e
    }
  }
  const stop = () => {
    void call('unlink')
    close()
  }
  return (
    <Dialog open onClose={stop} title={t('Connect a panel')}>
      {code ? (
        <div className="grid gap-4">
          <p>{t('Your browser opened. Sign in there and agree if it shows the same code:')}</p>
          <p className="selectable text-center font-mono text-2xl font-semibold tracking-widest">
            {code.code}
          </p>
          <p className="text-sm text-dim">{t('Nothing opened? Copy this address into your browser:')}</p>
          <Code copyText={code.url}>{code.url}</Code>
          <div className="flex items-center justify-between gap-3">
            <span role="status">
              <Badge tone="info">{t('Waiting')}</Badge>
            </span>
            <Button onClick={stop}>{t('Cancel')}</Button>
          </div>
        </div>
      ) : pin ? (
        <Form
          className="grid gap-4"
          submit={t('Trust and connect')}
          danger
          cancel={() => setPin(null)}
          onSubmit={() => start(pin)}
        >
          <Note kind="warn">
            {t(
              'Nobody vouches for the certificate of this panel. That is normal for a panel without a domain of its own. Compare the fingerprint with the one your browser shows.',
            )}
          </Note>
          <Code>{pin}</Code>
        </Form>
      ) : (
        <Form submit={t('Continue')} cancel={close} onSubmit={() => start(null)}>
          <Field label={t('Address of the panel')} hint={t('The same as in your browser')}>
            <Input
              autoFocus
              required
              spellCheck={false}
              placeholder="https://panel.example.com"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          </Field>
        </Form>
      )}
    </Dialog>
  )
}
