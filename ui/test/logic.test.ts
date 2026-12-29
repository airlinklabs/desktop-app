import { expect, test } from 'vitest'
import { sideOf } from '../src/lib/dock.ts'
import { fits } from '../src/lib/drag.ts'
import type { Entry } from '../src/lib/ipc.ts'
import { readLink } from '../src/lib/links.ts'
import { badName, base, crumbs, join, parent, quoted, rights, sorted } from '../src/lib/path.ts'
import { layout, leaves, MAX, type Pane, steps, type Tabs } from '../src/lib/tabs.ts'
import { modded, retype, wordAt } from '../src/panes/touch.tsx'
import { parseTarget } from '../src/views/hosts.tsx'

const pane = (id: string): Pane => ({
  id,
  title: id,
  content: { type: 'files', place: { kind: 'local' }, path: '/' },
})
const empty: Tabs = { current: null, tabs: [], panes: {} }
const shape = (s: Tabs) => s.tabs.map((t) => `${t.id}:${leaves(t.root).join('')}`).join(' ')
const whole = (s: Tabs) => {
  const { panes } = layout(s.tabs[0]!.root)
  return Object.values(panes).reduce((a, r) => a + r.width * r.height, 0)
}

test('panes stand on any side of each other, move and close', () => {
  let s = steps.open(empty, pane('a'), 't1')
  s = steps.split(s, pane('b'), 'a')
  s = steps.split(s, pane('c'), 'a', 'left')
  expect(shape(s)).toBe('t1:cab')
  s = steps.split(s, pane('d'), 'b', 'top')
  expect(layout(s.tabs[0]!.root).panes).toMatchObject({
    c: { left: 0, width: 25, height: 100 },
    a: { left: 25, width: 25 },
    d: { left: 50, top: 0, height: 50 },
    b: { left: 50, top: 50, height: 50 },
  })
  expect(whole(s)).toBe(10_000)
  s = steps.dock(s, { pane: 'c' }, 'b', 'right')
  expect(shape(s)).toBe('t1:adbc')
  expect(steps.dock(s, { pane: 'c' }, 'c', 'right')).toBe(s)
  s = steps.swap(s, 'a', 'c')
  expect(shape(s)).toBe('t1:cdba')
  s = steps.alone(s, 'd', 't2')
  expect([shape(s), s.current]).toEqual(['t1:cba t2:d', 't2'])
  expect(steps.alone(s, 'd', 't3')).toBe(s)
  s = steps.dock(s, { tab: 't1' }, 'd', 'bottom')
  expect([shape(s), s.current]).toEqual(['t2:dcba', 't2'])
  // The last pane of a tab takes the tab along.
  s = steps.open(s, pane('e'), 't3')
  s = steps.dock(s, { pane: 'e' }, 'a', 'left')
  expect(shape(s)).toBe('t2:dcbea')
  for (const p of ['e', 'd', 'a', 'b']) s = steps.close(s, p)
  expect([shape(s), s.tabs[0]!.active, whole(s)]).toEqual(['t2:c', 'c', 10_000])
  expect(steps.close(s, 'c')).toEqual(empty)
})
test('a tab has a limit and dividers move', () => {
  let s = steps.open(empty, pane('0'), 't')
  for (let i = 1; i <= MAX; i++) s = steps.split(s, pane(String(i)), s.tabs[0]!.active)
  expect(leaves(s.tabs[0]!.root)).toHaveLength(MAX)
  expect(s.panes[MAX]).toBeUndefined()
  const bar = layout(s.tabs[0]!.root).bars[0]!
  s = steps.size(s, bar.id, 30)
  expect(layout(s.tabs[0]!.root).panes[0]!.width).toBe(30)
  expect(whole(s)).toBeCloseTo(10_000)
  s = steps.open(s, pane('x'), 't2')
  expect(steps.dock(s, { tab: 't2' }, '0', 'left')).toBe(s)
  expect(steps.order(s, 't2', 't').tabs.map((t) => t.id)).toEqual(['t2', 't'])
})
test('paths of all systems', () => {
  expect(['/a/b', '/a', 'C:/x', 'C:', 'C:/', '/'].map(parent)).toEqual(['/a', '/', 'C:', '/', '/', '/'])
  expect(join('/', 'a')).toBe('/a')
  expect(join('C:', 'a')).toBe('C:/a')
  expect(base('/a/b/')).toBe('b')
  expect(crumbs('/a/b').map((c) => c.path)).toEqual(['/a', '/a/b'])
  expect(crumbs('C:/Users').map((c) => c.path)).toEqual(['C:', 'C:/Users'])
  expect(['a', '.', '..', ' ', 'a/b'].map(badName)).toEqual([false, true, true, true, true])
  expect(quoted("it's $(x)")).toBe(`'it'\\''s $(x)'`)
  expect(rights(0o754)).toBe('rwxr-xr--')
})
test('folders come first and numbers count', () => {
  const e = (name: string, dir = false, size = 0): Entry => ({
    name,
    dir,
    size,
    kind: dir ? 'dir' : 'file',
    modified: 0,
    mode: null,
  })
  const l = [e('f10', false, 1), e('f2', false, 5), e('z', true), e('a', true)]
  expect(sorted(l, 'name', false).map((x) => x.name)).toEqual(['a', 'z', 'f2', 'f10'])
  expect(sorted(l, 'name', true).map((x) => x.name)).toEqual(['z', 'a', 'f10', 'f2'])
  expect(sorted(l, 'size', true).map((x) => x.name)).toEqual(['a', 'z', 'f2', 'f10'])
})
test('a folder does not fit into itself', () => {
  const place = { kind: 'host', id: 'h' } as const
  const c = { place, paths: ['/a/b'] }
  expect(fits(c, { place, dir: '/a/b' })).toBe(false)
  expect(fits(c, { place, dir: '/a/b/c' })).toBe(false)
  expect(fits(c, { place, dir: '/a/bc' })).toBe(true)
  expect(fits(c, { place: { kind: 'local' }, dir: '/a/b' })).toBe(true)
})
test('addresses as people type them', () => {
  expect(parseTarget('root@example.com')).toEqual({ user: 'root', address: 'example.com', port: 22 })
  expect(parseTarget('ssh me@10.0.0.1 -p 2222')).toEqual({ user: 'me', address: '10.0.0.1', port: 2222 })
  expect(parseTarget('me@host:2200')).toEqual({ user: 'me', address: 'host', port: 2200 })
  expect(parseTarget('me@[::1]:2200')).toEqual({ user: 'me', address: '::1', port: 2200 })
  expect(parseTarget('a@b:99999')).toBeNull()
})
test('the nearest edge decides', () => {
  const r = { left: 100, top: 0, width: 400, height: 200 }
  expect(sideOf(r, 120, 100)).toEqual({ side: 'left', middle: false })
  expect(sideOf(r, 480, 90).side).toBe('right')
  expect(sideOf(r, 300, 20).side).toBe('top')
  expect(sideOf(r, 310, 190).side).toBe('bottom')
  expect(sideOf(r, 300, 100).middle).toBe(true)
})
test('links of the panel', () => {
  const o = 'https://panel.example.com:8443'
  const take = (x: unknown) => Buffer.from(JSON.stringify(x)).toString('base64url')
  const of = (path: string) => readLink(o + path)?.target
  expect(readLink(`${o}/servers/ab12`)).toEqual({ origin: o, target: { kind: 'server', id: 'ab12' } })
  expect(of('/window/ab12/console')).toEqual({ kind: 'server', id: 'ab12' })
  expect(of('/vms/01-a')).toEqual({ kind: 'vm', id: '01-a' })
  expect(of('/')).toEqual({ kind: 'panel' })
  expect(of('/servers/new')).toEqual({ kind: 'panel' })
  expect(of(`/servers/ab12/files?path=a&take=${take(['a', 'ä & b+.txt', 'c'])}`)).toEqual({
    kind: 'files',
    id: 'ab12',
    root: 'a',
    names: ['ä & b+.txt', 'c'],
  })
  for (const bad of [['a', '../x'], ['a', '..'], ['..', 'x'], ['a'], ['a', 1], 'a'])
    expect(of(`/servers/ab12/files?take=${take(bad)}`)).toBeUndefined()
  expect(readLink('https://example.com/news/1')).toBeNull()
  expect(readLink('javascript:alert(1)')).toBeNull()
})

test('what the keyboard of a phone changes reaches the shell once', () => {
  let shell = ''
  let sent = ''
  for (const now of ['h', 'he', 'hel', 'help', 'hello', 'hello ', 'Hallo ', 'Hallo 😀', 'Hallo ']) {
    for (const c of retype(sent, now)) shell = c === '\x7f' ? [...shell].slice(0, -1).join('') : shell + c
    sent = now
    expect(shell).toBe(now)
  }
  expect(retype('ls', 'ls\n')).toBe('\r')
})
test('holding a finger down selects what belongs together', () => {
  const l = 'see (/var/log/syslog) now'
  expect(l.slice(...((a) => [a[0], a[0] + a[1]] as const)(wordAt(l, 9)))).toBe('/var/log/syslog')
  expect(wordAt(l, 3)).toEqual([3, 1])
})

test('keys of the row on a phone are applied to what is typed', () => {
  const k = (d: string, ctrl: boolean, alt = false) => modded(d, { ctrl, alt })
  expect(k('c', true)).toBe('\x03')
  expect(k('[', true)).toBe('\x1b')
  expect(k(' ', true)).toBe('\0')
  expect(k('b', false, true)).toBe('\x1bb')
  expect(k('ä', true)).toBe('ä')
  expect(k('pasted', true)).toBe('pasted')
})
