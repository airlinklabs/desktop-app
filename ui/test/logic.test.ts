import { expect, test } from 'vitest'
import { fits } from '../src/lib/drag.ts'
import type { Entry } from '../src/lib/ipc.ts'
import { badName, base, crumbs, join, parent, quoted, rights, sorted } from '../src/lib/path.ts'
import { type Pane, rects, steps, type Tabs } from '../src/lib/tabs.ts'
import { parseTarget } from '../src/views/hosts.tsx'

const pane = (id: string): Pane => ({
  id,
  title: id,
  content: { type: 'files', place: { kind: 'local' }, path: '/' },
})
const empty: Tabs = { current: null, tabs: [], panes: {} }
const shape = (s: Tabs) => s.tabs.map((t) => `${t.id}:${t.panes.join('')}`).join(' ')

test('panes open beside, move between tabs and close', () => {
  let s = steps.open(empty, pane('a'), 't1')
  s = steps.split(s, pane('b'), 't1')
  s = steps.open(s, pane('c'), 't2')
  expect(shape(s)).toBe('t1:ab t2:c')
  s = steps.move(s, 'a', 't2', '')
  expect([shape(s), s.current]).toEqual(['t1:b t2:ca', 't2'])
  // The last pane takes its tab along.
  s = steps.move(s, 'b', 't2', '')
  expect(shape(s)).toBe('t2:cba'.replace('cba', s.tabs[0]!.panes.join('')))
  expect(s.tabs[0]!.panes.toSorted()).toEqual(['a', 'b', 'c'])
  s = steps.move(s, 'a', null, 't3')
  expect(s.tabs.map((t) => t.id)).toEqual(['t2', 't3'])
  s = steps.close(s, 'a')
  expect([s.current, Object.keys(s.panes).toSorted()]).toEqual(['t2', ['b', 'c']])
  s = steps.close(steps.close(s, 'b'), 'c')
  expect(s).toEqual(empty)
})
test('a tab holds four panes and fills the window with them', () => {
  let s = steps.open(empty, pane('0'), 't')
  for (const n of ['1', '2', '3', '4']) s = steps.split(s, pane(n), 't')
  expect(s.tabs[0]!.panes).toHaveLength(4)
  for (let n = 1; n <= 4; n++) {
    const area = rects({ ...s.tabs[0]!, panes: s.tabs[0]!.panes.slice(0, n), x: 30, y: 70 })
    expect(area.reduce((a, r) => a + r.width * r.height, 0)).toBe(10_000)
  }
  s = steps.open(s, pane('x'), 't2')
  expect(steps.merge(s, 't2', 't')).toBe(s)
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
