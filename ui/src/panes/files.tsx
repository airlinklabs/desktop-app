import { useVirtualizer } from '@tanstack/react-virtual'
import {
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  EllipsisVertical,
  File,
  FileArchive,
  FileAudio,
  FileImage,
  FileSymlink,
  FileText,
  FileVideo,
  Folder,
  LayoutGrid,
  List,
  Plus,
  RotateCw,
  Search,
} from 'lucide-react'
import { memo, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { placeName, touch, touched } from '../lib/core.ts'
import { begin, type Cargo, clipboard, paste, useDrop } from '../lib/drag.ts'
import { call, codeOf, type Entry, type Place } from '../lib/ipc.ts'
import { editHere } from '../lib/links.ts'
import {
  badName,
  base,
  crumbs,
  isRoot,
  join,
  parent,
  placeKey,
  rights,
  type SortBy,
  samePlace,
  sorted,
} from '../lib/path.ts'
import { isPhone, isTouch, phone, useNarrow } from '../lib/phone.ts'
import { setLocal, useLocal } from '../lib/prefs.ts'
import { leading, openOnce, open as openPane, type Pane, patchPane } from '../lib/tabs.ts'
import { ApiError } from '../panel/lib/fail.ts'
import { canExtract, kindOf } from '../panel/lib/files.ts'
import { bytes, dateTime } from '../panel/lib/format.ts'
import { t } from '../panel/lib/i18n.ts'
import {
  Button,
  ContextMenu,
  clsx,
  confirm,
  copy as copyText,
  Dialog,
  EmptyState,
  errorText,
  Field,
  Form,
  IconButton,
  Input,
  Load,
  Menu,
  type MenuItem,
  toast,
  toastError,
} from '../panel/ui/core.tsx'

/** Fingers need more room. */
const ROW = isTouch() ? 48 : 32
const CELL = { w: 116, h: 108 }

export function icon(e: Pick<Entry, 'name' | 'dir' | 'kind'>, className: string) {
  if (e.dir) return <Folder className={clsx(className, 'fill-info/20 text-info')} />
  if (e.kind === 'link') return <FileSymlink className={clsx(className, 'text-dim')} />
  const I =
    {
      image: FileImage,
      audio: FileAudio,
      video: FileVideo,
      archive: FileArchive,
      markdown: FileText,
      text: FileText,
      binary: File,
    }[kindOf(e.name)] ?? File
  return <I className={clsx(className, 'text-dim')} />
}
type Ask = { t: 'rights'; entries: Entry[] } | { t: 'archive'; names: string[] } | null

export function FilesPane({ pane, active, visible }: { pane: Pane; active: boolean; visible: boolean }) {
  const { place, path } = pane.content as Extract<Pane['content'], { type: 'files' }>
  const prefs = useLocal()
  const root = useRef<HTMLDivElement>(null)
  const scroll = useRef<HTMLDivElement>(null)
  const [list, setList] = useState<Entry[] | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [loading, setLoading] = useState(false)
  const [sort, setSort] = useState<{ by: SortBy; down: boolean }>({ by: 'name', down: false })
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [cursor, setCursor] = useState('')
  const anchor = useRef('')
  const [renaming, setRenaming] = useState<string | null>(null)
  const [making, setMaking] = useState<'dir' | 'file' | null>(null)
  const [query, setQuery] = useState('')
  const [found, setFound] = useState<{ text: string; paths: string[] } | null>(null)
  const [ask, setAsk] = useState<Ask>(null)
  const [address, setAddress] = useState<string | null>(null)
  const past = useRef<{ back: { place: Place; path: string }[]; forward: { place: Place; path: string }[] }>({
    back: [],
    forward: [],
  })
  const [width, setWidth] = useState(900)
  const [band, setBand] = useState<{ x: number; y: number; w: number; h: number } | null>(null)
  const cut = clipboard.use()
  const wish = useRef<string[] | null>(null)
  const turn = useRef(0)
  const where = `${placeKey(place)}\n${path}`

  // ── Reading ───────────────────────────────────────────────────────────
  const read = useCallback(
    async (quiet = false) => {
      const mine = ++turn.current
      if (!quiet) {
        setLoading(true)
        setError(null)
      }
      try {
        if (isPhone && place.kind === 'local' && !(await phone<{ ok: boolean }>('files')).ok)
          throw new ApiError(0, 'phone_files')
        const dir = path || (await call<string>('fs_home', { place }))
        const l = await call<Entry[]>('fs_list', { place, path: dir })
        if (mine !== turn.current) return
        if (!path) return patchPane(pane.id, { content: { type: 'files', place, path: dir } })
        setList(l)
        setError(null)
        const names = new Set(l.map((e) => e.name))
        if (wish.current) {
          const w = wish.current.filter((n) => names.has(n))
          wish.current = null
          setChosen(new Set(w))
          if (w[0]) setCursor(w[0])
        } else setChosen((c) => new Set([...c].filter((n) => names.has(n))))
      } catch (e) {
        if (mine === turn.current && (!quiet || codeOf(e) === 'phone_files')) setError(e)
      }
      if (mine === turn.current) setLoading(false)
    },
    [where, pane.id],
  )
  useEffect(() => {
    setList(null)
    setFound(null)
    setQuery('')
    setRenaming(null)
    setMaking(null)
    setChosen(new Set())
    setCursor('')
    scroll.current?.scrollTo(0, 0)
    void read()
    patchPane(pane.id, {
      title: isRoot(path) || !path ? placeName(place) : `${placeName(place)} · ${base(path)}`,
    })
  }, [where])
  useEffect(() => {
    const again = (e: Event) => (e as CustomEvent).detail === placeKey(place) && void read(true)
    const focus = () => visible && void read(true)
    touched.addEventListener('files', again)
    window.addEventListener('focus', focus)
    document.addEventListener('visibilitychange', focus)
    return () => {
      touched.removeEventListener('files', again)
      window.removeEventListener('focus', focus)
      document.removeEventListener('visibilitychange', focus)
    }
  }, [read, visible])
  useEffect(() => {
    const see = new ResizeObserver(([e]) => setWidth(e!.contentRect.width))
    see.observe(scroll.current!)
    return () => see.disconnect()
  }, [])
  useEffect(() => {
    if (visible && active && !root.current?.contains(document.activeElement)) scroll.current?.focus()
  }, [visible, active])

  const goTo = (p: string, at: Place = place, remember = true) => {
    if (samePlace(at, place) && p === path) return void read()
    if (remember) {
      past.current.back.push({ place, path })
      past.current.forward = []
    }
    patchPane(pane.id, { content: { type: 'files', place: at, path: p } })
  }
  // The places at the left of the window lead the active file manager.
  useEffect(() => {
    leading.set(pane.id, (p, x) => goTo(x, p))
    return () => void leading.delete(pane.id)
  })
  const walk = (from: 'back' | 'forward') => {
    const x = past.current[from].pop()
    if (!x) return
    past.current[from === 'back' ? 'forward' : 'back'].push({ place, path })
    goTo(x.path, x.place, false)
  }
  const up = () => {
    if (isRoot(path)) return
    wish.current = [base(path)]
    goTo(parent(path))
  }

  const shown = useMemo(() => {
    const q = query.toLocaleLowerCase()
    const all = (list ?? []).filter(
      (e) => (prefs.hidden || !e.name.startsWith('.')) && (!q || e.name.toLocaleLowerCase().includes(q)),
    )
    return sorted(all, sort.by, sort.down)
  }, [list, prefs.hidden, query, sort])
  const picked = shown.filter((e) => chosen.has(e.name))
  const at = (names: string[]) => names.map((n) => join(path, n))
  const grid = prefs.view === 'grid'
  const columns = grid ? Math.max(1, Math.floor(width / CELL.w)) : 1
  const lines = Math.ceil(shown.length / columns)
  const height = grid ? CELL.h : ROW
  const rows = useVirtualizer({
    count: lines,
    getScrollElement: () => scroll.current,
    estimateSize: () => height,
    overscan: 12,
  })
  useEffect(() => rows.measure(), [height, columns])

  // ── Doing ─────────────────────────────────────────────────────────────
  const run = async (f: () => Promise<unknown>, wanted?: string[]) => {
    try {
      await f()
      if (wanted) wish.current = wanted
      touch(place)
      return true
    } catch (e) {
      toastError(e)
      return false
    }
  }
  const openEntry = async (e: Entry, how?: 'editor' | 'program') => {
    const p = join(path, e.name)
    if (e.dir) return goTo(p)
    const kind = kindOf(e.name)
    const text = ['text', 'markdown'].includes(kind)
    if (how === 'editor' || (!how && text)) return openOnce({ type: 'editor', place, path: p }, e.name)
    if (!how && canExtract(e.name) && !(await call<boolean>('opens', { name: e.name }))) return extract(e)
    try {
      await call('open_file', { place, path: p })
    } catch (x) {
      if (codeOf(x) === 'cancelled') return
      toast(errorText(x), { bad: true })
    }
  }
  const remove = async (forever = false) => {
    if (!picked.length) return
    const paths = at(picked.map((e) => e.name))
    const gone = forever || place.kind === 'host'
    if (gone) {
      const ok = await confirm({
        title:
          paths.length === 1
            ? t('Delete {name}?', { name: picked[0]!.name })
            : t('{n, plural, one {Delete # item?} other {Delete # items?}}', { n: paths.length }),
        body: t('This cannot be undone.'),
        action: t('Delete'),
        danger: true,
      })
      if (!ok) return
    }
    try {
      const ids = await call<string[]>('fs_remove', { place, paths, forever })
      touch(place)
      const text = t('{n, plural, one {# item deleted} other {# items deleted}}', { n: paths.length })
      if (ids.length)
        toast(text, {
          action: { label: t('Undo'), run: () => void run(() => call('fs_restore', { place, ids })) },
        })
      else if (!gone)
        toast(t('{n, plural, one {# item} other {# items}} moved to the recycle bin', { n: paths.length }))
    } catch (e) {
      touch(place)
      if (codeOf(e) === 'no_trash') return remove(true)
      toastError(e)
    }
    scroll.current?.focus()
  }
  const extract = (e: Entry) =>
    run(async () => {
      toast(t('Extracting {name}', { name: e.name }))
      await call('fs_extract', { place, path: join(path, e.name), dir: path })
    })
  const rename = async (from: string, to: string) => {
    setRenaming(null)
    scroll.current?.focus()
    if (from === to) return
    if (badName(to)) return void toast(t('This name is not possible.'), { bad: true })
    await run(() => call('fs_rename', { place, from: join(path, from), to: join(path, to) }), [to])
  }
  const make = async (kind: 'dir' | 'file', name: string) => {
    setMaking(null)
    scroll.current?.focus()
    if (!name) return
    if (badName(name)) return void toast(t('This name is not possible.'), { bad: true })
    const ok = await run(
      () => call(kind === 'dir' ? 'fs_mkdir' : 'fs_touch', { place, path: join(path, name) }),
      [name],
    )
    if (ok && kind === 'file') openOnce({ type: 'editor', place, path: join(path, name) }, name)
  }
  const take = (cut: boolean) => {
    if (picked.length) clipboard.set({ place, paths: at(picked.map((e) => e.name)), cut })
  }
  const deep = async (text: string) => {
    if (!text.trim()) return setFound(null)
    setLoading(true)
    try {
      setFound({ text, paths: await call<string[]>('fs_search', { place, dir: path, text }) })
    } catch (e) {
      toastError(e)
    }
    setLoading(false)
  }

  // ── Selecting ─────────────────────────────────────────────────────────
  const index = (n: string) => shown.findIndex((e) => e.name === n)
  const range = (a: string, b: string) => {
    const [i, j] = [index(a), index(b)].sort((x, y) => x - y) as [number, number]
    return new Set(shown.slice(Math.max(0, i), j + 1).map((e) => e.name))
  }
  /** A finger opens. Once something is selected, it selects more. */
  const tap = (e: Entry) => {
    if (chosen.size) choose(e.name, { ctrl: true, shift: false })
    else void openEntry(e)
  }
  const choose = (n: string, m: { ctrl: boolean; shift: boolean }) => {
    setCursor(n)
    if (m.shift && anchor.current) return setChosen(range(anchor.current, n))
    anchor.current = n
    if (!m.ctrl) return setChosen(new Set([n]))
    const next = new Set(chosen)
    next.has(n) ? next.delete(n) : next.add(n)
    setChosen(next)
  }
  const step = (by: number, m: { shift: boolean }) => {
    if (!shown.length) return
    const i = index(cursor)
    const n = shown[Math.max(0, Math.min(shown.length - 1, i < 0 ? 0 : i + by))]!.name
    if (!m.shift) anchor.current = n
    setCursor(n)
    setChosen(m.shift ? range(anchor.current || n, n) : new Set([n]))
    rows.scrollToIndex(Math.floor(index(n) / columns))
  }
  const typed = useRef({ text: '', at: 0 })
  const keys = (e: React.KeyboardEvent) => {
    if (renaming || making || (e.target as HTMLElement).closest('input')) return
    const main = navigator.platform.startsWith('Mac') ? e.metaKey : e.ctrlKey
    const page = Math.max(1, Math.floor((scroll.current?.clientHeight ?? 300) / height) - 1) * columns
    const one = picked.length === 1 ? picked[0] : undefined
    const does: Record<string, () => void> = main
      ? {
          a: () => setChosen(new Set(shown.map((x) => x.name))),
          c: () => take(false),
          x: () => take(true),
          v: () => void paste({ place, dir: path }),
          r: () => void read(),
          f: () => root.current?.querySelector<HTMLInputElement>('[data-search]')?.focus(),
          l: () => setAddress(path),
          h: () => setLocal({ hidden: !prefs.hidden }),
          arrowup: up,
          arrowdown: () => one && void openEntry(one),
        }
      : e.altKey
        ? { arrowleft: () => walk('back'), arrowright: () => walk('forward'), arrowup: up }
        : {
            arrowdown: () => step(columns, { shift: e.shiftKey }),
            arrowup: () => step(-columns, { shift: e.shiftKey }),
            ...(grid
              ? {
                  arrowright: () => step(1, { shift: e.shiftKey }),
                  arrowleft: () => step(-1, { shift: e.shiftKey }),
                }
              : {}),
            home: () => step(-shown.length, { shift: e.shiftKey }),
            end: () => step(shown.length, { shift: e.shiftKey }),
            pageup: () => step(-page, { shift: e.shiftKey }),
            pagedown: () => step(page, { shift: e.shiftKey }),
            enter: () => one && void openEntry(one),
            backspace: up,
            delete: () => void remove(e.shiftKey),
            f2: () => one && setRenaming(one.name),
            f5: () => void read(),
            escape: () => (found ? setFound(null) : query ? setQuery('') : setChosen(new Set())),
            contextmenu: () => {},
          }
    const k = e.key.toLowerCase()
    if (does[k]) {
      e.preventDefault()
      e.stopPropagation()
      return does[k]()
    }
    // Typing a name jumps to it.
    if (main || e.altKey || e.key.length !== 1) return
    const now = Date.now()
    typed.current = { text: now - typed.current.at > 900 ? k : typed.current.text + k, at: now }
    const same = [...typed.current.text].every((c) => c === typed.current.text[0])
    const text = same ? typed.current.text[0]! : typed.current.text
    const from = same ? index(cursor) + 1 : 0
    const hit = [...shown.slice(from), ...shown.slice(0, from)].find((x) =>
      x.name.toLowerCase().startsWith(text),
    )
    if (hit) {
      choose(hit.name, { ctrl: false, shift: false })
      rows.scrollToIndex(Math.floor(index(hit.name) / columns))
    }
  }
  /** Pulls up a frame that selects what it touches. */
  const frame = (e: React.PointerEvent) => {
    if (e.button !== 0 || e.pointerType === 'touch') return
    const el = scroll.current!
    const box = el.getBoundingClientRect()
    if (e.clientX > box.left + el.clientWidth) return
    const add = e.ctrlKey || e.metaKey ? chosen : new Set<string>()
    const start = { x: e.clientX - box.left, y: e.clientY - box.top + el.scrollTop }
    let last = { x: e.clientX, y: e.clientY }
    let on = false
    const draw = () => {
      const x = Math.max(0, Math.min(el.clientWidth, last.x - box.left))
      const y = Math.max(0, Math.min(rows.getTotalSize() + 400, last.y - box.top + el.scrollTop))
      const b = {
        x: Math.min(x, start.x),
        y: Math.min(y, start.y),
        w: Math.abs(x - start.x),
        h: Math.abs(y - start.y),
      }
      setBand(b)
      const next = new Set(add)
      const [r0, r1] = [Math.floor(b.y / height), Math.floor((b.y + b.h) / height)]
      const [c0, c1] = grid ? [Math.floor(b.x / CELL.w), Math.floor((b.x + b.w) / CELL.w)] : [0, 0]
      for (let r = r0; r <= r1; r++)
        for (let c = c0; c <= Math.min(c1, columns - 1); c++) {
          const x = shown[r * columns + c]
          if (x) next.add(x.name)
        }
      setChosen(next)
    }
    const move = (m: PointerEvent) => {
      last = { x: m.clientX, y: m.clientY }
      if (!on && Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 5) return
      on = true
      draw()
    }
    // At the edge the list goes on.
    const timer = setInterval(() => {
      if (!on) return
      const d = last.y > box.bottom - 20 ? 14 : last.y < box.top + 20 ? -14 : 0
      if (!d) return
      el.scrollTop += d
      draw()
    }, 30)
    const end = () => {
      clearInterval(timer)
      removeEventListener('pointermove', move)
      removeEventListener('pointerup', end)
      removeEventListener('pointercancel', end)
      setBand(null)
      if (on) addEventListener('click', (k) => k.stopPropagation(), { capture: true, once: true })
      setTimeout(() => el.focus())
    }
    addEventListener('pointermove', move)
    addEventListener('pointerup', end)
    addEventListener('pointercancel', end)
  }
  const press = (e: React.PointerEvent, x: Entry) => {
    if (e.pointerType === 'touch') {
      // Selected a moment before the menu of a long press opens, which is about what is selected.
      const timer = setTimeout(() => !chosen.has(x.name) && choose(x.name, { ctrl: true, shift: false }), 350)
      const no = () => clearTimeout(timer)
      for (const k of ['pointerup', 'pointercancel', 'pointermove'] as const)
        addEventListener(
          k,
          (m) =>
            (k !== 'pointermove' || Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) > 8) && no(),
          { once: k !== 'pointermove', signal: AbortSignal.timeout(600) },
        )
      return
    }
    const grip = (e.target as HTMLElement).closest('[data-grip]') || chosen.has(x.name)
    if (!grip) return frame(e)
    e.stopPropagation()
    begin(e, (): Cargo => {
      // Dragging something that is not selected drags only that.
      const names = chosen.has(x.name) ? picked.map((y) => y.name) : [x.name]
      if (!chosen.has(x.name)) choose(x.name, { ctrl: false, shift: false })
      return { place, paths: at(names) }
    })
  }

  // What was clicked to get here may be gone, and the keys have to keep working.
  useEffect(() => {
    const now = document.activeElement
    if (now === document.body || (root.current?.contains(now) && now?.tagName !== 'INPUT'))
      scroll.current?.focus()
  }, [path, found])

  const here = useDrop({ into: () => (path ? { place, dir: path } : null) })
  const one = picked.length === 1 ? picked[0]! : null
  const files = picked.length > 0
  const isCut = (n: string) => !!cut?.cut && samePlace(cut.place, place) && cut.paths.includes(join(path, n))
  const newMenu: MenuItem[] = [
    { label: t('New folder'), icon: <Folder />, onClick: () => setMaking('dir') },
    { label: t('New file'), icon: <FileText />, onClick: () => setMaking('file') },
  ]
  const narrow = useNarrow()
  const [seek, setSeek] = useState(false)
  const menu: (MenuItem | '-' | false | null | undefined)[] = files
    ? [
        one && { label: t('Open'), onClick: () => void openEntry(one) },
        one && !one.dir && { label: t('Edit here'), onClick: () => void openEntry(one, 'editor') },
        one &&
          !one.dir && {
            label: t('Open in an editor'),
            onClick: () => void editHere(place, join(path, one.name)).catch(toastError),
          },
        one && !one.dir && { label: t('Open with a program'), onClick: () => void openEntry(one, 'program') },
        one?.dir && {
          label: t('Open beside'),
          onClick: () => openPane({ type: 'files', place, path: join(path, one.name) }, one.name, true),
        },
        one &&
          !one.dir &&
          canExtract(one.name) && { label: t('Extract here'), onClick: () => void extract(one) },
        '-',
        { label: t('Cut'), onClick: () => take(true) },
        { label: t('Copy'), onClick: () => take(false) },
        !!cut && { label: t('Paste'), onClick: () => void paste({ place, dir: path }) },
        '-',
        one && { label: t('Rename'), onClick: () => setRenaming(one.name) },
        {
          label: t('Create archive'),
          onClick: () => setAsk({ t: 'archive', names: picked.map((e) => e.name) }),
        },
        picked.some((e) => e.mode !== null) && {
          label: t('Permissions'),
          onClick: () => setAsk({ t: 'rights', entries: picked }),
        },
        { label: t('Copy path'), onClick: () => void copyText(at(picked.map((e) => e.name)).join('\n')) },
        place.kind === 'local' &&
          one && {
            label: t('Show in the file manager'),
            onClick: () => void call('reveal', { path: join(path, one.name) }).catch(toastError),
          },
        '-',
        { label: t('Delete'), danger: true, onClick: () => void remove() },
      ]
    : [
        ...newMenu,
        narrow && { label: t('Search'), onClick: () => setSeek(true) },
        narrow && {
          label: grid ? t('List') : t('Icons'),
          onClick: () => setLocal({ view: grid ? 'list' : 'grid' }),
        },
        '-',
        { label: t('Paste'), disabled: !cut, onClick: () => void paste({ place, dir: path }) },
        { label: t('Select all'), onClick: () => setChosen(new Set(shown.map((e) => e.name))) },
        '-',
        {
          label: t('Show hidden files'),
          checked: prefs.hidden,
          onClick: () => setLocal({ hidden: !prefs.hidden }),
        },
        { label: t('Refresh'), onClick: () => void read() },
        { label: t('Copy path'), onClick: () => void copyText(path) },
        place.kind === 'host' && {
          label: t('Open terminal'),
          onClick: () => openPane({ type: 'term', target: place }, placeName(place), true),
        },
      ]
  const wide = width > 640
  const cols = wide ? 'minmax(0,1fr) 92px 142px 124px' : 'minmax(0,1fr) 80px'
  const head = (by: SortBy, label: string, className?: string) => (
    <button
      type="button"
      role="columnheader"
      aria-sort={sort.by === by ? (sort.down ? 'descending' : 'ascending') : 'none'}
      className={clsx(
        'flex h-8 items-center gap-1 truncate px-2 text-start text-sm text-dim hover:text-ink',
        className,
      )}
      onClick={() => setSort({ by, down: sort.by === by ? !sort.down : by !== 'name' })}
    >
      {label}
      {sort.by === by &&
        (sort.down ? <ChevronDown className="size-3.5" /> : <ChevronUp className="size-3.5" />)}
    </button>
  )
  return (
    <div ref={root} className="flex h-full min-h-0 bg-panel" onKeyDown={keys}>
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="flex min-h-11 flex-none items-center gap-0.5 border-b px-1.5">
          {!narrow && (
            <>
              <IconButton
                size="sm"
                label={t('Back')}
                disabled={!past.current.back.length}
                icon={<ArrowLeft className="size-4 rtl:-scale-x-100" />}
                onClick={() => walk('back')}
              />
              <IconButton
                size="sm"
                label={t('Forward')}
                disabled={!past.current.forward.length}
                icon={<ArrowRight className="size-4 rtl:-scale-x-100" />}
                onClick={() => walk('forward')}
              />
            </>
          )}
          <IconButton
            size="sm"
            label={t('Up')}
            disabled={isRoot(path)}
            icon={<ArrowUp className="size-4" />}
            onClick={up}
          />
          {!narrow && (
            <IconButton
              size="sm"
              label={t('Refresh')}
              icon={<RotateCw className={clsx('size-4', loading && 'animate-spin')} />}
              onClick={() => read()}
            />
          )}
          {address !== null ? (
            <form
              className="mx-1 min-w-0 flex-1"
              onSubmit={(e) => {
                e.preventDefault()
                setAddress(null)
                goTo(address.trim().replace(/(.)\/+$/, '$1') || '/')
              }}
            >
              <Input
                autoFocus
                aria-label={t('Path')}
                className="min-h-8! font-mono text-sm"
                spellCheck={false}
                value={address}
                onFocus={(e) => e.target.select()}
                onChange={(e) => setAddress(e.target.value)}
                onBlur={() => setAddress(null)}
                onKeyDown={(e) => {
                  if (e.key !== 'Escape') return
                  setAddress(null)
                  scroll.current?.focus()
                }}
              />
            </form>
          ) : (
            <nav
              aria-label={t('Path')}
              className="mx-1 flex h-8 min-w-24 flex-1 cursor-text items-center justify-end overflow-hidden rounded-md border border-edge bg-field px-1"
              onClick={(e) => e.target === e.currentTarget && setAddress(path)}
            >
              <Crumb name={placeName(place)} place={place} path="/" go={() => goTo('/')} />
              {crumbs(path)
                .slice(-8)
                .map((c) => (
                  <Crumb
                    key={c.path}
                    name={c.name}
                    place={place}
                    path={c.path}
                    go={() => goTo(c.path)}
                    next
                  />
                ))}
            </nav>
          )}
          <form
            hidden={narrow && !seek && !query}
            className={clsx('relative min-w-9', wide ? 'w-44' : 'w-28')}
            onSubmit={(e) => {
              e.preventDefault()
              void deep(query)
            }}
          >
            <Search
              aria-hidden
              className="pointer-events-none absolute start-2.5 top-1/2 size-3.5 -translate-y-1/2 text-dim"
            />
            <Input
              data-search
              aria-label={t('Search')}
              placeholder={t('Search')}
              title={t('Enter also searches in subfolders')}
              className="min-h-8! ps-8! text-sm"
              value={query}
              onChange={(e) => {
                setQuery(e.target.value)
                if (!e.target.value) setFound(null)
              }}
              onKeyDown={(e) => {
                if (e.key !== 'Escape') return
                setQuery('')
                setFound(null)
                scroll.current?.focus()
              }}
            />
          </form>
          {!narrow && (
            <IconButton
              size="sm"
              label={grid ? t('List') : t('Icons')}
              icon={grid ? <List className="size-4" /> : <LayoutGrid className="size-4" />}
              onClick={() => setLocal({ view: grid ? 'list' : 'grid' })}
            />
          )}
          <Menu
            trigger={
              <button
                type="button"
                aria-label={narrow ? t('More actions') : t('New')}
                className="grid size-8 flex-none place-items-center rounded-md hover:bg-raise pointer-coarse:size-11"
              >
                {narrow ? <EllipsisVertical className="size-5" /> : <Plus className="size-4" />}
              </button>
            }
            items={narrow ? menu : newMenu}
          />
        </div>
        {!grid && !found && (
          <div role="row" className="grid flex-none border-b px-2" style={{ gridTemplateColumns: cols }}>
            {head('name', t('Name'))}
            {head('size', t('Size'), 'justify-end')}
            {wide && head('modified', t('Changed'), 'ps-5!')}
            {wide && head('mode', t('Permissions'))}
          </div>
        )}
        {codeOf(error) === 'phone_files' && (
          <EmptyState
            title={t('Files of this phone')}
            hint={t('Android asks you once whether Airlink may see and change them.')}
            action={
              <Button variant="primary" onClick={() => void phone('askFiles').catch(toastError)}>
                {t('Allow access')}
              </Button>
            }
          />
        )}
        <ContextMenu
          className={codeOf(error) === 'phone_files' ? 'hidden' : 'min-h-0 flex-1'}
          items={found ? [] : menu}
        >
          <div
            ref={(el) => {
              scroll.current = el
              here(el)
            }}
            role="grid"
            aria-label={placeName(place)}
            aria-multiselectable
            tabIndex={0}
            className="relative h-full overflow-y-auto outline-none"
            onPointerDown={(e) => {
              if (!found && !(e.target as HTMLElement).closest('[data-entry],input')) {
                if (e.button === 0 && !e.ctrlKey && !e.metaKey) setChosen(new Set())
                if (e.button === 2) setChosen(new Set())
                frame(e)
              }
            }}
          >
            {making && (
              <div className="flex h-9 items-center gap-2.5 border-b px-4">
                {icon({ name: '', dir: making === 'dir', kind: 'file' }, 'size-4')}
                <NameInput
                  value=""
                  label={making === 'dir' ? t('Name of the folder') : t('Name of the file')}
                  done={(n) => make(making, n)}
                />
              </div>
            )}
            {found ? (
              <Results
                found={found}
                root={path}
                go={(p) => {
                  wish.current = [base(p)]
                  setFound(null)
                  setQuery('')
                  goTo(parent(p))
                }}
              />
            ) : (
              <Load
                q={{ isLoading: !list && !error, error, refetch: read }}
                rows={8}
                empty={
                  !shown.length &&
                  !making && (
                    <EmptyState
                      title={query ? t('Nothing found') : t('This folder is empty')}
                      hint={
                        query ? t('Enter also searches in subfolders') : t('Drop files here to copy them.')
                      }
                    />
                  )
                }
              >
                <div style={{ height: rows.getTotalSize() }}>
                  {rows.getVirtualItems().map((v) =>
                    shown.slice(v.index * columns, (v.index + 1) * columns).map((e, c) => (
                      <Item
                        key={e.name}
                        entry={e}
                        grid={grid}
                        style={
                          grid
                            ? { top: v.start, insetInlineStart: c * CELL.w, width: CELL.w, height: CELL.h }
                            : { top: v.start, height: ROW, width: '100%', gridTemplateColumns: cols }
                        }
                        wide={wide}
                        chosen={chosen.has(e.name)}
                        cursor={cursor === e.name}
                        cut={isCut(e.name)}
                        renaming={renaming === e.name}
                        target={e.dir ? { place, dir: join(path, e.name) } : null}
                        onRest={() => goTo(join(path, e.name))}
                        onPress={(x) => {
                          if (x.button === 2 && !chosen.has(e.name))
                            choose(e.name, { ctrl: false, shift: false })
                          press(x, e)
                        }}
                        onClick={(x) =>
                          (x.nativeEvent as PointerEvent).pointerType === 'touch'
                            ? tap(e)
                            : choose(e.name, { ctrl: x.ctrlKey || x.metaKey, shift: x.shiftKey })
                        }
                        onOpen={() => void openEntry(e)}
                        onRename={(n) => void rename(e.name, n)}
                      />
                    )),
                  )}
                </div>
              </Load>
            )}
            {band && (
              <div
                aria-hidden
                className="pointer-events-none absolute border border-info bg-info/15"
                style={{ left: band.x, top: band.y, width: band.w, height: band.h }}
              />
            )}
          </div>
        </ContextMenu>
        {/* What was copied elsewhere waits here, because a phone has no Ctrl+V. */}
        {narrow && cut && (
          <div className="flex flex-none items-center gap-2 border-t bg-info/15 px-3 py-2">
            <span className="min-w-0 flex-1 truncate text-sm">
              {cut.paths.length === 1
                ? base(cut.paths[0]!)
                : t('{n, plural, one {# item} other {# items}}', { n: cut.paths.length })}
            </span>
            <Button size="sm" onClick={() => clipboard.set(null)}>
              {t('Cancel')}
            </Button>
            <Button
              size="sm"
              variant="primary"
              onClick={async () => {
                await paste({ place, dir: path })
                clipboard.set(null)
              }}
            >
              {t('Paste here')}
            </Button>
          </div>
        )}
        <p role="status" className="flex h-7 flex-none items-center gap-3 border-t px-4 text-xs text-dim">
          <span>{t('{n, plural, one {# item} other {# items}}', { n: shown.length })}</span>
          {files && (
            <span>
              {t('{n} selected', { n: picked.length })}
              {picked.some((e) => !e.dir) &&
                ` · ${bytes(picked.reduce((n, e) => n + (e.dir ? 0 : e.size), 0))}`}
            </span>
          )}
        </p>
      </div>
      {ask?.t === 'archive' && (
        <Dialog open onClose={() => setAsk(null)} title={t('Create archive')}>
          <Archive
            names={ask.names}
            done={() => setAsk(null)}
            run={async (target) => {
              await call('fs_archive', { place, dir: path, names: ask.names, target })
              wish.current = [target]
              touch(place)
            }}
          />
        </Dialog>
      )}
      {ask?.t === 'rights' && (
        <Dialog
          open
          onClose={() => setAsk(null)}
          title={t('Permissions')}
          description={
            ask.entries.length === 1 ? ask.entries[0]!.name : t('{n} selected', { n: ask.entries.length })
          }
        >
          <Rights
            start={ask.entries[0]!.mode ?? 0o644}
            close={() => setAsk(null)}
            run={async (mode) => {
              for (const e of ask.entries) await call('fs_chmod', { place, path: join(path, e.name), mode })
              touch(place)
            }}
          />
        </Dialog>
      )}
    </div>
  )
}
function Crumb({
  name,
  place,
  path,
  go,
  next,
}: {
  name: string
  place: Place
  path: string
  go: () => void
  next?: boolean
}) {
  const ref = useDrop({ into: () => ({ place, dir: path }) })
  return (
    <>
      {next && <ChevronRight aria-hidden className="size-3.5 flex-none text-dim rtl:-scale-x-100" />}
      <button
        ref={ref}
        type="button"
        className="max-w-48 flex-none truncate rounded px-1.5 py-0.5 text-sm last:me-auto hover:bg-raise"
        onClick={go}
      >
        {name}
      </button>
    </>
  )
}
interface ItemProps {
  entry: Entry
  grid: boolean
  wide: boolean
  style: React.CSSProperties
  chosen: boolean
  cursor: boolean
  cut: boolean
  renaming: boolean
  target: { place: Place; dir: string } | null
  onRest: () => void
  onPress: (e: React.PointerEvent) => void
  onClick: (e: React.MouseEvent) => void
  onOpen: () => void
  onRename: (n: string) => void
}
const Item = memo(function Item({
  entry: e,
  grid,
  wide,
  style,
  chosen,
  cursor,
  cut,
  renaming,
  target,
  ...on
}: ItemProps) {
  const ref = useDrop(target ? { into: () => target, rest: on.onRest } : { into: () => null })
  const name: ReactNode = renaming ? (
    <NameInput value={e.name} label={t('New name')} done={on.onRename} />
  ) : (
    <span className={grid ? 'line-clamp-2 text-center text-sm' : 'truncate'} title={e.name}>
      {e.name}
    </span>
  )
  return (
    <div
      ref={target ? ref : undefined}
      role="row"
      data-entry={e.name}
      aria-selected={chosen}
      className={clsx(
        'absolute',
        grid ? 'flex flex-col items-center gap-1.5 rounded-lg px-1.5 py-2.5' : 'grid items-center px-2',
        chosen ? 'bg-info/15' : 'hover:bg-raise/60',
        cursor && 'outline -outline-offset-1 outline-edge',
        cut && 'opacity-50',
      )}
      style={style}
      onPointerDown={renaming ? undefined : on.onPress}
      onClick={renaming ? undefined : on.onClick}
      onDoubleClick={renaming ? undefined : on.onOpen}
    >
      {grid ? (
        <div data-grip className="flex w-full min-w-0 flex-col items-center gap-1.5">
          {icon(e, 'size-10 stroke-1')}
          {name}
        </div>
      ) : (
        <>
          <span role="gridcell" className="flex min-w-0 items-center px-2">
            <span data-grip className={clsx('flex min-w-0 items-center gap-2.5', renaming && 'flex-1')}>
              {icon(e, 'size-4 flex-none')}
              {name}
            </span>
          </span>
          <span role="gridcell" className="truncate px-2 text-end text-sm text-dim">
            {e.dir ? '' : bytes(e.size)}
          </span>
          {wide && (
            <span role="gridcell" className="truncate ps-5 text-sm text-dim">
              {e.modified ? dateTime(e.modified, { dateStyle: 'short', timeStyle: 'short' }) : ''}
            </span>
          )}
          {wide && (
            <span role="gridcell" className="truncate px-2 font-mono text-xs text-dim">
              {e.mode === null ? '' : rights(e.mode)}
            </span>
          )}
        </>
      )}
    </div>
  )
})
/** Enter and leaving the field accept, Escape does not. */
function NameInput({ value, label, done }: { value: string; label: string; done: (n: string) => void }) {
  const [text, setText] = useState(value)
  const over = useRef(false)
  const end = (n: string) => {
    if (over.current) return
    over.current = true
    done(n.trim())
  }
  return (
    <Input
      autoFocus
      aria-label={label}
      placeholder={label}
      spellCheck={false}
      className="min-h-7! min-w-40 max-w-md px-2!"
      value={text}
      onFocus={(e) => {
        const dot = value.lastIndexOf('.')
        e.target.setSelectionRange(0, dot > 0 ? dot : value.length)
      }}
      onChange={(e) => setText(e.target.value)}
      onBlur={() => end(text)}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Enter') end(text)
        if (e.key === 'Escape') end(value)
      }}
    />
  )
}
function Results({
  found,
  root,
  go,
}: {
  found: { text: string; paths: string[] }
  root: string
  go: (p: string) => void
}) {
  if (!found.paths.length)
    return (
      <EmptyState
        title={t('Nothing found')}
        hint={t('Searched for “{text}” in all subfolders.', { text: found.text })}
      />
    )
  return (
    <ul>
      {found.paths.map((p) => (
        <li key={p}>
          <button
            type="button"
            className="flex w-full min-w-0 items-baseline gap-3 px-4 py-1.5 text-start hover:bg-raise"
            onClick={() => go(p)}
          >
            <span className="flex-none">{base(p)}</span>
            <span className="truncate text-sm text-dim">
              {parent(p).slice(root === '/' ? 1 : root.length + 1)}
            </span>
          </button>
        </li>
      ))}
    </ul>
  )
}
function Archive({
  names,
  run,
  done,
}: {
  names: string[]
  run: (target: string) => Promise<void>
  done: () => void
}) {
  const [name, setName] = useState(`${names.length === 1 ? names[0] : 'archive'}.tar.gz`)
  return (
    <Form
      submit={t('Create')}
      cancel={done}
      disabled={badName(name)}
      onSubmit={async () => {
        await run(/\.(tar\.gz|tgz)$/i.test(name) ? name : `${name}.tar.gz`)
        done()
      }}
    >
      <Field label={t('Name')}>
        <Input autoFocus value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
    </Form>
  )
}
function Rights({
  start,
  run,
  close,
}: {
  start: number
  run: (mode: number) => Promise<void>
  close: () => void
}) {
  const [mode, setMode] = useState(start & 0o777)
  const who = [t('Owner'), t('Group'), t('Everyone')]
  const what = [t('Read'), t('Write'), t('Run')]
  return (
    <Form
      submit={t('Save')}
      cancel={close}
      onSubmit={async () => {
        await run(mode)
        close()
      }}
    >
      <table className="w-full">
        <thead>
          <tr>
            <td />
            {what.map((w) => (
              <th key={w} scope="col" className="pb-1 text-sm font-medium text-dim">
                {w}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {who.map((w, i) => (
            <tr key={w}>
              <th scope="row" className="py-1 text-start font-medium">
                {w}
              </th>
              {what.map((x, j) => {
                const bit = 1 << (8 - i * 3 - j)
                return (
                  <td key={x} className="text-center">
                    <input
                      type="checkbox"
                      aria-label={`${w}: ${x}`}
                      className="size-4 accent-(--ink)"
                      checked={!!(mode & bit)}
                      onChange={() => setMode(mode ^ bit)}
                    />
                  </td>
                )
              })}
            </tr>
          ))}
        </tbody>
      </table>
      <Field label={t('As a number')}>
        <Input
          className="font-mono"
          inputMode="numeric"
          pattern="[0-7]{3}"
          key={mode}
          defaultValue={mode.toString(8).padStart(3, '0')}
          onBlur={(e) => /^[0-7]{3}$/.test(e.target.value) && setMode(Number.parseInt(e.target.value, 8))}
        />
      </Field>
    </Form>
  )
}
