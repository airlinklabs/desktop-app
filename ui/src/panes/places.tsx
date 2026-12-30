import { Download, FileText, Folder, HardDrive, House, Image, Monitor, SquareTerminal } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'
import { here, saved } from '../lib/core.ts'
import { carry, type Load } from '../lib/dock.ts'
import { useDrop } from '../lib/drag.ts'
import { call, type Entry, type Place } from '../lib/ipc.ts'
import { files, localShell, machine } from '../lib/open.ts'
import { join, samePlace } from '../lib/path.ts'
import { type Kind, loadOf, type Thing, ThingIcon, useThings } from '../lib/things.tsx'
import { t } from '../panel/lib/i18n.ts'
import { clsx } from '../panel/ui/core.tsx'

const usual = ['Desktop', 'Documents', 'Downloads', 'Pictures']
let known: { home: string; folders: string[]; drives: string[] } | null = null
/** Folders of this computer that people look for first. */
async function local() {
  if (known) return known
  const place = { kind: 'local' }
  const home = await call<string>('fs_home', { place })
  const inside = await call<Entry[]>('fs_list', { place, path: home }).catch(() => [])
  const drives = /^[A-Z]:/i.test(home)
    ? (await call<Entry[]>('fs_list', { place, path: '/' })).map((d) => d.name)
    : ['/']
  known = { home, drives, folders: usual.filter((n) => inside.some((e) => e.dir && e.name === n)) }
  return known
}
/**
 * Everything that can be opened, at the left of the window. A click shows it in the active file manager, or opens it.
 * Every row can be dragged to any side of a pane, and takes files.
 */
export function Places({
  place,
  path,
  go,
}: {
  place: Place | null
  path: string
  go: ((p: Place, path: string) => void) | null
}) {
  const [mine, setHere] = useState(known)
  const s = saved.use()
  const all = useThings()
  useEffect(() => void local().then(setHere, () => {}), [])
  const pc: Place = { kind: 'local' }
  const icons: Record<string, ReactNode> = {
    Desktop: <Monitor />,
    Documents: <FileText />,
    Downloads: <Download />,
    Pictures: <Image />,
  }
  const names: Record<string, string> = {
    Desktop: t('Desktop'),
    Documents: t('Documents'),
    Downloads: t('Downloads'),
    Pictures: t('Pictures'),
  }
  const row = (p: Place, dir: string, name: string, icon: ReactNode) => (
    <Row
      key={`${dir}${name}`}
      to={{ place: p, dir }}
      name={name}
      icon={icon}
      on={!!place && samePlace(p, place) && path === dir}
      load={() => ({
        title: name,
        ways: [{ label: t('Files'), icon: <Folder />, run: (w) => files(p, dir, w) }],
      })}
      go={() => (go ? go(p, dir) : void files(p, dir))}
    />
  )
  const list = (kind: Kind, panel?: string) =>
    all.filter((x) => x.kind === kind && (x.kind === 'host' || x.panel.id === panel))
  const things = (l: Thing[]) =>
    l.map((x) => (
      <Row
        key={x.key}
        name={x.name}
        icon={<ThingIcon x={x} />}
        on={!!x.place && !!place && samePlace(x.place, place)}
        {...(x.place ? { to: { place: x.place, dir: x.kind === 'host' || x.kind === 'vm' ? '' : '/' } } : {})}
        load={() => loadOf(x)}
        go={async () => {
          if (!go) return void x.ways[0].run(false)
          if (x.place) return go(x.place, x.kind === 'host' || x.kind === 'vm' ? '' : '/')
          const id = x.kind === 'vm' ? await machine(x.panel.id, x.key) : null
          if (id) go({ kind: 'host', id }, '')
        }}
      />
    ))
  const own = list('host')
  return (
    <nav
      data-part="side"
      aria-label={t('Places')}
      className="w-52 flex-none overflow-y-auto border-e bg-side p-2"
    >
      {own.length > 0 && <Title>{t('SSH hosts')}</Title>}
      {things(own)}
      {s.panels.map((p) => {
        const mine = (['server', 'site', 'vm'] as const).flatMap((k) => list(k, p.id))
        return (
          mine.length > 0 && (
            <div key={p.id}>
              <Title>{p.name || 'Airlink'}</Title>
              {things(mine)}
            </div>
          )
        )
      })}
      <Title>{here()}</Title>
      <Row
        name={t('Local terminal')}
        icon={<SquareTerminal />}
        on={false}
        load={() => ({
          title: t('This computer'),
          ways: [{ label: t('Terminal'), icon: <SquareTerminal />, run: localShell }],
        })}
        go={() => void localShell()}
      />
      {mine && (
        <>
          {row(pc, mine.home, t('Home folder'), <House />)}
          {mine.folders.map((f) => row(pc, join(mine.home, f), names[f]!, icons[f]))}
          {mine.drives.map((d) => row(pc, d, d === '/' ? t('Computer') : d, <HardDrive />))}
        </>
      )}
    </nav>
  )
}
const Title = ({ children }: { children: ReactNode }) => (
  <p className="truncate px-2 pt-3 pb-1 text-xs font-medium text-dim first:pt-1">{children}</p>
)
function Row({
  name,
  icon,
  on,
  go,
  to,
  load,
}: {
  name: string
  icon: ReactNode
  on: boolean
  go: () => unknown
  to?: { place: Place; dir: string }
  load: () => Load
}) {
  // Without a known folder there is nothing to copy into yet, but resting on it opens it.
  const ref = useDrop({ into: () => (to?.dir ? to : null), rest: () => void go() })
  return (
    <button
      ref={ref}
      type="button"
      title={name}
      aria-current={on || undefined}
      onClick={() => void go()}
      onPointerDown={(e) => carry(e, load)}
      className={clsx(
        'flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 text-start text-sm [&>svg]:size-4 [&>svg]:flex-none',
        on ? 'bg-raise text-ink' : 'text-dim hover:bg-raise/60 hover:text-ink',
      )}
    >
      {icon}
      <span className="truncate">{name}</span>
    </button>
  )
}
