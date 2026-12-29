import type { Entry, Place } from './ipc.ts'

/** Paths have slashes everywhere, also those of Windows. `C:` is a root like `/`. */
export const base = (p: string) => p.replace(/\/+$/, '').split('/').at(-1) || p
export const isRoot = (p: string) => p === '' || p === '/'
export function join(dir: string, name: string) {
  return dir === '' || dir.endsWith('/') ? dir + name : `${dir}/${name}`
}
export function parent(p: string) {
  const s = p.replace(/\/+$/, '')
  const i = s.lastIndexOf('/')
  // Above a drive there is the list of all drives.
  if (i < 0) return p.startsWith('/') || /^[A-Za-z]:$/.test(s) ? '/' : ''
  return i === 0 ? '/' : s.slice(0, i)
}
/** The folders of a path, for the address bar. */
export function crumbs(p: string): { name: string; path: string }[] {
  const parts = p.split('/').filter(Boolean)
  const start = p.startsWith('/') ? '/' : ''
  return parts.map((name, i) => ({ name, path: start + parts.slice(0, i + 1).join('/') }))
}
export const samePlace = (a: Place, b: Place) =>
  a.kind === b.kind &&
  (a.kind === 'local' ||
    (a.kind === 'host' && a.id === (b as typeof a).id) ||
    (a.kind === 'server' && a.id === (b as typeof a).id && a.panel === (b as typeof a).panel))
export const placeKey = (p: Place) =>
  p.kind === 'local' ? 'local' : p.kind === 'host' ? `host:${p.id}` : `server:${p.panel}:${p.id}`

export type SortBy = 'name' | 'size' | 'modified' | 'mode'
const order = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
/** Folders first, then by the chosen column, and by name where that is equal. */
export function sorted(list: Entry[], by: SortBy, down: boolean): Entry[] {
  const f = down ? -1 : 1
  return [...list].sort(
    (a, b) =>
      Number(b.dir) - Number(a.dir) ||
      f * (by === 'name' ? 0 : (a[by] ?? 0) - (b[by] ?? 0)) ||
      (by === 'name' ? f : 1) * order.compare(a.name, b.name),
  )
}
/** `rwxr-xr-x` */
export const rights = (m: number) =>
  [6, 3, 0].map((s) => ['r', 'w', 'x'].map((c, i) => ((m >> s) & (4 >> i) ? c : '-')).join('')).join('')
/** Names that some system does not accept, or that would lead somewhere else. */
export const badName = (n: string) => !n.trim() || n === '.' || n === '..' || /[/\0]/.test(n)
/** Safe to type into a POSIX shell. */
export const quoted = (p: string) => (/^[\w@%+=:,./-]+$/.test(p) ? p : `'${p.replaceAll("'", `'\\''`)}'`)
