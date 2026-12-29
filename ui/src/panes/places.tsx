import { Boxes, Cpu, Download, FileText, Globe, HardDrive, House, Image, Monitor, Server } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'
import { hostName, overviews, saved } from '../lib/core.ts'
import { useDrop } from '../lib/drag.ts'
import { call, type Entry, type Place } from '../lib/ipc.ts'
import { machine } from '../lib/open.ts'
import { join, samePlace } from '../lib/path.ts'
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
/** Everything files can come from and go to, on the left like in the file manager of the computer. */
export function Places({
  place,
  path,
  go,
}: {
  place: Place
  path: string
  go: (p: Place, path: string) => void
}) {
  const [here, setHere] = useState(known)
  const s = saved.use()
  const all = overviews.use()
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
  const row = (p: Place, dir: string, name: string, icon: ReactNode, exact = false) => (
    <Row
      key={`${dir}${name}${p.kind === 'local' ? '' : p.id}`}
      to={{ place: p, dir }}
      name={name}
      icon={icon}
      on={samePlace(p, place) && (!exact || path === dir)}
      go={() => go(p, dir)}
    />
  )
  const own = s.hosts.filter((h) => !h.link)
  return (
    <nav aria-label={t('Places')} className="w-48 flex-none overflow-y-auto border-e bg-side p-2">
      <Title>{t('This computer')}</Title>
      {here && (
        <>
          {row(pc, here.home, t('Home folder'), <House />, true)}
          {here.folders.map((f) => row(pc, join(here.home, f), names[f]!, icons[f], true))}
          {here.drives.map((d) => row(pc, d, d === '/' ? t('Computer') : d, <HardDrive />, true))}
        </>
      )}
      {own.length > 0 && <Title>{t('Hosts')}</Title>}
      {own.map((h) => row({ kind: 'host', id: h.id }, '', hostName(h), <Server />))}
      {s.panels.map((p) => {
        const o = all[p.id]?.data
        if (!o || o.servers.length + o.vms.length === 0) return null
        return (
          <div key={p.id}>
            <Title>{p.name || 'Airlink'}</Title>
            {o.servers.map((x) =>
              row(
                { kind: 'server', panel: p.id, id: x.id },
                '/',
                x.name,
                x.kind === 'site' ? <Globe /> : <Boxes />,
              ),
            )}
            {o.vms.map((v) => {
              const h = s.hosts.find((x) => x.link?.vm === v.id && x.link.panel === p.id)
              return h ? (
                row({ kind: 'host', id: h.id }, '', v.name, <Cpu />)
              ) : (
                <Row
                  key={v.id}
                  name={v.name}
                  icon={<Cpu />}
                  on={false}
                  go={async () => {
                    const id = await machine(p.id, v.id)
                    if (id) go({ kind: 'host', id }, '')
                  }}
                />
              )
            })}
          </div>
        )
      })}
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
}: {
  name: string
  icon: ReactNode
  on: boolean
  go: () => void
  to?: { place: Place; dir: string }
}) {
  // Without a known folder there is nothing to copy into yet, but resting on it opens it.
  const ref = useDrop({ into: () => (to?.dir ? to : null), rest: go })
  return (
    <button
      ref={ref}
      type="button"
      title={name}
      aria-current={on || undefined}
      onClick={go}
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
