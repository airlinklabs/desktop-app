import { Folder, Globe, Monitor, MonitorPlay, Server as Rack, SquareCode, SquareTerminal } from 'lucide-react'
import { type ReactNode, useEffect } from 'react'
import { t } from '../panel/lib/i18n.ts'
import { clsx, store } from '../panel/ui/core.tsx'
import { hostName, overviews, saved } from './core.ts'
import type { Load, Way } from './dock.ts'
import {
  call,
  type Host,
  type Overview,
  type Panel,
  type Place,
  type Saved,
  type Server,
  type Vm,
} from './ipc.ts'
import { files, serverConsole, shell, vmFiles, vmOpen } from './open.ts'
import { isPhone } from './phone.ts'

/** Everything that somebody can open: SSH hosts, and what the panels have. */
export type Kind = 'host' | 'server' | 'site' | 'vm'
interface Common {
  key: string
  name: string
  sub: string
  /** Where its files are. A machine that was never opened has no place yet. */
  place: Place | null
  ways: [Way, Way]
}
export type Thing = Common &
  (
    | { kind: 'host'; host: Host }
    | { kind: 'server' | 'site'; panel: Panel; server: Server }
    | { kind: 'vm'; panel: Panel; vm: Vm }
  )
const terminal = (run: Way['run']): Way => ({ label: t('Terminal'), icon: <SquareTerminal />, run })
const folder = (run: Way['run']): Way => ({ label: t('Files'), icon: <Folder />, run })

export function listThings(s: Saved, all: Record<string, { data?: Overview }>): Thing[] {
  const hosts = s.hosts
    .filter((h) => !h.link)
    .map((host): Thing => {
      const place = { kind: 'host', id: host.id } as const
      return {
        kind: 'host',
        key: host.id,
        name: hostName(host),
        sub: `${host.user}@${host.address}${host.port === 22 ? '' : `:${host.port}`}`,
        host,
        place,
        ways: [terminal((w) => shell(host, w)), folder((w) => files(place, '', w))],
      }
    })
  return [
    ...hosts,
    ...s.panels.flatMap((panel) => {
      const o = all[panel.id]?.data
      const servers = (o?.servers ?? []).map((server): Thing => {
        const place = { kind: 'server', panel: panel.id, id: server.id } as const
        return {
          kind: server.kind,
          key: server.id,
          name: server.name,
          sub:
            server.site?.host ??
            (server.address ? `${server.address.host}:${server.address.port}` : server.image.name),
          panel,
          server,
          place,
          ways: [
            {
              label: t('Console'),
              icon: <SquareCode />,
              run: (w) => serverConsole(panel.id, server, w),
            },
            folder((w) => files(place, '/', w)),
          ],
        }
      })
      const vms = (o?.vms ?? []).map((vm): Thing => {
        const h = s.hosts.find((x) => x.link?.vm === vm.id && x.link.panel === panel.id)
        return {
          kind: 'vm',
          key: vm.id,
          name: vm.name,
          sub: vm.host ?? vm.addresses[0] ?? vm.image ?? vm.os,
          panel,
          vm,
          place: h ? { kind: 'host', id: h.id } : null,
          ways: [
            { label: t('Connect'), icon: <MonitorPlay />, run: (w) => vmOpen(panel.id, vm, w) },
            folder((w) => vmFiles(panel.id, vm, w)),
          ],
        }
      })
      return [...servers, ...vms]
    }),
  ]
}
export const useThings = () => listThings(saved.use(), overviews.use())
export const thing = (key: string) =>
  listThings(saved.get(), overviews.get()).find((x) => x.key === key) ?? null
/** Several things are carried and opened together. Out of the window they become shortcuts. */
export const loadOf = (x: Thing, more: Thing[] = []): Load => {
  const all = more.includes(x) ? more : [x]
  const one = all.length === 1
  return {
    title: one ? x.name : t('{n} selected', { n: all.length }),
    key: x.key,
    ways: one
      ? x.ways
      : x.ways.map((w, i) => ({
          label: i ? w.label : t('Open'),
          icon: w.icon,
          run: async (where) => {
            await w.run(where)
            for (const y of all) if (y !== x) await y.ways[i]!.run(false)
          },
        })),
    ...(isPhone
      ? {}
      : { out: () => Promise.all(all.map((y) => call<string>('shortcut', { name: y.name, key: y.key }))) }),
  }
}

// ── Icons ───────────────────────────────────────────────────────────────
const pictures = store<Record<string, string | null>>({})
/** The same signs as in the panel. A game server shows the picture that players see. */
export function ThingIcon({ x, big }: { x: Thing; big?: boolean }) {
  const all = pictures.use()
  const game = x.kind === 'server' && x.server.image.features?.includes('eula')
  const src = game ? all[x.key] : null
  useEffect(() => {
    if (!game || x.key in pictures.get()) return
    pictures.set({ ...pictures.get(), [x.key]: null })
    call<string | null>('picture', { panel: x.panel.id, id: x.key }).then(
      (v) => pictures.set({ ...pictures.get(), [x.key]: v }),
      () => {},
    )
  }, [x.key, game])
  if (src)
    return (
      <img
        src={src}
        alt=""
        draggable={false}
        className={clsx(
          'flex-none object-contain [image-rendering:pixelated]',
          big ? 'size-10 rounded-lg' : 'size-4 rounded-xs',
        )}
      />
    )
  const icon: ReactNode = {
    host: <SquareTerminal />,
    server: <Rack />,
    site: <Globe />,
    vm: <Monitor />,
  }[x.kind]
  return big ? (
    <span className="grid size-10 flex-none place-items-center rounded-lg bg-raise [&>svg]:size-5">
      {icon}
    </span>
  ) : (
    icon
  )
}
