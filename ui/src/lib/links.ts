import { kindOf } from '../panel/lib/files.ts'
import { t } from '../panel/lib/i18n.ts'
import { store, toast, toastError } from '../panel/ui/core.tsx'
import { loadPanel, overviews, saved } from './core.ts'
import type { Load } from './dock.ts'
import type { Cargo } from './drag.ts'
import { type AppLink, call, codeOf, type Panel } from './ipc.ts'
import { serverConsole } from './open.ts'
import { base, join } from './path.ts'
import { isPhone } from './phone.ts'
import { getLocal } from './prefs.ts'
import { openOnce } from './tabs.ts'
import { loadOf, thing } from './things.tsx'

/** The dialog that connects a panel, with what is already known about it. */
/** The dialog for codes of other devices, empty to type one in */
export const code = store<string | null>(null)
export const connecting = store<{ url?: string; ticket?: AppLink } | null>(null)

export type Target =
  | { kind: 'panel' }
  | { kind: 'server' | 'vm'; id: string }
  | { kind: 'files'; id: string; root: string; names: string[] }
/** What an address of the panel shows. Nothing for addresses that no panel has. */
export function readLink(text: string): { origin: string; target: Target } | null {
  if (!/^https?:\/\//.test(text)) return null
  let u: URL
  try {
    u = new URL(text)
  } catch {
    return null
  }
  const [, area, id, view] = u.pathname.replace(/^\/window\//, '/servers/').split('/')
  const known = id && /^[\w-]+$/.test(id) && id !== 'new' ? id : null
  if (area === 'vms' && known) return { origin: u.origin, target: { kind: 'vm', id: known } }
  if (area === 'servers' && known) {
    const take = u.searchParams.get('take')
    if (view === 'files' && take)
      try {
        const bytes = Uint8Array.from(atob(take.replace(/-/g, '+').replace(/_/g, '/')), (c) =>
          c.charCodeAt(0),
        )
        const all = JSON.parse(new TextDecoder().decode(bytes))
        if (!Array.isArray(all) || all.length < 2 || !all.every((x) => typeof x === 'string')) return null
        const [root, ...names] = all as [string, ...string[]]
        // Names only, so nothing above the folder can be meant.
        const parts = [...root.split('/'), ...names]
        if (names.some((n) => !n || n.includes('/')) || parts.some((n) => n === '..' || n === '.'))
          return null
        return { origin: u.origin, target: { kind: 'files', id: known, root, names } }
      } catch {
        return null
      }
    return { origin: u.origin, target: { kind: 'server', id: known } }
  }
  return !area || ['servers', 'vms', 'websites', 'admin', 'account'].includes(area)
    ? { origin: u.origin, target: { kind: 'panel' } }
    : null
}
const byOrigin = (origin: string) => saved.get().panels.find((p) => new URL(p.url).origin === origin)
const byHost = (host: string) => saved.get().panels.find((p) => new URL(p.url).host === host)

/** What a link that is dragged over the window stands for. */
export async function carryLink(text: string): Promise<{ cargo: Cargo } | { load: Load } | null> {
  const l = readLink(text)
  if (!l) return null
  const { host } = new URL(l.origin)
  const p = byOrigin(l.origin)
  if (!p)
    return {
      load: { title: t('Connect {name}', { name: host }), any: () => connecting.set({ url: l.origin }) },
    }
  const { target } = l
  if (target.kind === 'panel')
    return {
      load: {
        title: p.name || host,
        any: () => toast(t('{name} is already connected', { name: p.name || host })),
      },
    }
  const key = await keyOf(p, target.id)
  const x = key ? thing(key) : null
  if (!x || (target.kind === 'files' && x.place?.kind !== 'server')) {
    const no = () => toast(t('This is not among your servers in this panel.'), { bad: true })
    return { load: { title: host, any: no } }
  }
  if (target.kind !== 'files') return { load: loadOf(x) }
  const root = `/${target.root.replace(/^\/+/, '')}`
  return { cargo: { place: x.place!, paths: target.names.map((n) => join(root, n)) } }
}
async function keyOf(p: Panel, id: string) {
  const look = () => {
    const o = overviews.get()[p.id]?.data
    return (o?.servers.find((s) => s.id === id || s.shortId === id) ?? o?.vms.find((v) => v.id === id))?.id
  }
  if (!look()) await loadPanel(p.id)
  return look()
}

/** Links with which the panel opens something here. They wait until the vault is open. */
export async function follow() {
  for (const l of await call<AppLink[]>('links_take')) {
    if (l.code) {
      void call('front')
      code.set(l.code)
      continue
    }
    if (l.open) {
      void call('front')
      const find = () => thing(l.open!)
      if (!find()) await Promise.all(saved.get().panels.map((p) => loadPanel(p.id)))
      const x = find()
      if (x) await x.ways[0].run(false)
      else
        toast(t('What this shortcut opens is not here any more, or its panel does not answer.'), {
          bad: true,
        })
      continue
    }
    const p = byHost(l.host)
    if (l.connect || !p) {
      void call('front')
      connecting.set(l.connect ? { ticket: l } : { url: l.host })
      if (!l.connect) toast(t('Connect this panel first. Then open it there again.'))
      continue
    }
    try {
      const r = await call<{ kind: 'edit' | 'console'; serverId: string; serverName: string; path: string }>(
        'link_open',
        { panel: p.id, ticket: l.ticket },
      )
      if (r.kind === 'console') {
        void call('front')
        serverConsole(p.id, { id: r.serverId, name: r.serverName })
      } else
        await editHere(
          { kind: 'server', panel: p.id, id: r.serverId },
          `/${r.path.replace(/^\/+/, '')}`,
          true,
        )
    } catch (e) {
      void call('front')
      toastError(e)
    }
  }
}
/**
 * Opens a file in the editor of this computer, or in the one of the app if there is none. `usual` takes the program
 * that the system has for this kind of file instead.
 */
export async function editHere(place: Cargo['place'], path: string, usual = false) {
  try {
    // A phone has no editors. What is not text goes to its other apps.
    if (isPhone && usual && !['text', 'markdown'].includes(kindOf(base(path))))
      return await call<void>('open_file', { place, path })
    if (usual) await call('show_file', { place, path })
    else await call('edit_file', { place, path, editor: getLocal().editor || null })
    toast(
      usual
        ? t('{name} is open. Saving it there saves it on the server too.', { name: base(path) })
        : t('{name} is open in your editor. Saving there saves it here too.', { name: base(path) }),
    )
  } catch (e) {
    if (codeOf(e) !== 'no_editor') throw e
    void call('front')
    openOnce({ type: 'editor', place, path }, base(path))
  }
}
