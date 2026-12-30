import {
  ArrowDown,
  ChevronDown,
  ChevronUp,
  Ellipsis,
  Pause,
  Play,
  RotateCw,
  Search,
  Send,
  Square,
  X,
} from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useDrop } from '../lib/drag.ts'
import { call, failure, openTerminal } from '../lib/ipc.ts'
import { useNarrow } from '../lib/phone.ts'
import { attach } from '../lib/share.ts'
import { isOn, stateOf } from '../lib/state.ts'
import type { Pane } from '../lib/tabs.ts'
import { suggest, treeFor } from '../panel/lib/commands.ts'
import type { Line, Stats } from '../panel/lib/console.ts'
import { bytes, percent } from '../panel/lib/format.ts'
import { t } from '../panel/lib/i18n.ts'
import {
  Badge,
  Button,
  clsx,
  codeText,
  copy,
  errorText,
  IconButton,
  Input,
  Menu,
  type MenuItem,
  toast,
} from '../panel/ui/core.tsx'
import TerminalView, { type TerminalHandle, type View } from '../panel/ui/terminal.tsx'
import { Sharing } from './sharing.tsx'
import { typing } from './term.tsx'

const LIMIT = 10_000
const past = (id: string): string[] => {
  try {
    return JSON.parse(localStorage.getItem(`airlink.history.${id}`) ?? '[]')
  } catch {
    return []
  }
}
/** The console of a server or website, the way the panel shows it. */
export function ConsolePane({ pane, active, visible }: { pane: Pane; active: boolean; visible: boolean }) {
  const { panel, id } = pane.content as Extract<Pane['content'], { type: 'console' }>
  const handle = useRef<TerminalHandle | null>(null)
  const buffer = useRef<Line[]>([])
  const session = useRef<string | null>(null)
  const input = useRef<HTMLInputElement>(null)
  const [stats, setStats] = useState<Stats | null>(null)
  const [state, setState] = useState('offline')
  const [link, setLink] = useState('connecting')
  const [error, setError] = useState<unknown>(null)
  const [round, setRound] = useState(0)
  const [view, setView] = useState<View>({ level: 'all', times: false, paused: false })
  const [query, setQuery] = useState('')
  const [end, setEnd] = useState(true)
  const [text, setText] = useState('')
  const history = useRef({ list: past(id), at: -1, draft: '' })
  // What a game server here understands, for command suggestions. Loaded once.
  const [mc, setMc] = useState<{
    software?: string
    players: string[]
    plugins: { name: string; description: string; plugin: string }[]
  } | null>(null)
  const [pick, setPick] = useState(-1)
  const tree = useMemo(() => treeFor(mc?.software), [mc?.software])
  const sug = useMemo(
    () =>
      mc && text
        ? suggest(text, tree, { players: mc.players, history: history.current.list, plugins: mc.plugins })
        : { from: 0, list: [] },
    [mc, text, tree],
  )
  useEffect(() => {
    setPick(-1)
  }, [text])
  useEffect(() => {
    let gone = false
    void call<{
      supported: boolean
      software?: string
      players?: string[]
      plugins?: { name: string; description: string; plugin: string }[]
    }>('mc', { panel, id }).then(
      (r) => {
        if (!gone && r.supported)
          setMc({ software: r.software, players: r.players ?? [], plugins: r.plugins ?? [] })
      },
      () => {},
    )
    return () => {
      gone = true
    }
  }, [panel, id])
  const putSug = (i: number) => {
    const s = sug.list[i]
    if (!s) return
    setText(text.slice(0, sug.from) + s.text + (sug.from || !s.text.includes(' ') ? ' ' : ''))
    setPick(-1)
    input.current?.focus()
  }

  useEffect(() => {
    let gone = false
    setError(null)
    const push = (l: Line[], fresh: boolean) => {
      if (fresh) buffer.current = []
      buffer.current.push(...l)
      if (buffer.current.length > LIMIT * 1.2) buffer.current = buffer.current.slice(-LIMIT)
      handle.current?.push(l, fresh)
    }
    const message = (m: any) => {
      if (m.t === 'hello') {
        setState(m.state)
        setStats(m.stats)
        push(m.lines, !!m.fresh)
      } else if (m.t === 'lines') push(m.lines, false)
      else if (m.t === 'partial') handle.current?.partial(m.text)
      else if (m.t === 'state') setState(m.state)
      else if (m.t === 'stats') {
        setStats(m.stats)
        setState(m.stats.state ?? 'offline')
      } else if (m.t === 'error' && m.code !== 'node_offline') toast(codeText(m.code), { bad: true })
    }
    void openTerminal(
      { kind: 'console', panel, id },
      { cols: 80, rows: 24 },
      {
        note(n) {
          if (gone) return
          if (n.t === 'console') message(n.message)
          else if (n.t === 'link') setLink(n.link)
          else if (n.t === 'closed') {
            session.current = null
            setError(n.error ? failure(n.error) : new Error())
          }
        },
      },
    ).then(
      (s) => {
        if (gone) void call('term_close', { id: s })
        else session.current = s
      },
      (e) => !gone && setError(e),
    )
    return () => {
      gone = true
      if (session.current) void call('term_close', { id: session.current })
      session.current = null
    }
  }, [round])
  useEffect(() => {
    if (visible && active) input.current?.focus()
  }, [visible, active])

  const run = (command: string) => {
    if (!session.current || !['direct', 'relay'].includes(link))
      return void toast(t('The console is not connected.'), { bad: true })
    void call('term_send', { id: session.current, data: command }).catch((e) =>
      toast(errorText(e), { bad: true }),
    )
    const h = history.current
    h.list = [command, ...h.list.filter((x) => x !== command)].slice(0, 100)
    h.at = -1
    localStorage.setItem(`airlink.history.${id}`, JSON.stringify(h.list))
  }
  useEffect(() => {
    typing.set(pane.id, (x) => {
      const lines = x.replace(/\r/g, '\n').split('\n').filter(Boolean)
      if (/[\r\n]$/.test(x)) for (const l of lines) run(l)
      else setText((v) => v + x)
      input.current?.focus()
    })
    return () => void typing.delete(pane.id)
  })
  const narrow = useNarrow()
  // On a phone there is room for the command or for the search
  const [seek, setSeek] = useState(false)
  const hunt = narrow && seek
  const drop = useDrop({ into: () => ({ place: { kind: 'server', panel, id }, dir: '/' }) })
  const [tone, label] = stateOf(state)
  return (
    <div ref={drop} className="flex h-full min-h-0 flex-col bg-term">
      <div className="flex min-h-10 flex-none items-center gap-3 border-b bg-panel px-3">
        <Badge tone={tone}>{label}</Badge>
        {isOn(state) && stats && (
          <span className="truncate text-sm text-dim">
            CPU {percent(stats.cpu, stats.cpu < 10 ? 1 : 0)} · {bytes(stats.memory)}
            {stats.players != null &&
              ` · ${t('{n, plural, one {# player} other {# players}}', { n: stats.players })}`}
          </span>
        )}
        <span className="ms-auto flex items-center gap-1">
          {(link === 'connecting' || link === 'offline') && !error && (
            <span role="status" className="late truncate px-1 text-sm text-dim">
              {link === 'connecting' ? t('Connecting') : t('Connection lost. Trying again.')}
            </span>
          )}
          <Power panel={panel} id={id} state={state} />
          <IconButton
            size="sm"
            label={view.paused ? t('Continue output') : t('Pause output')}
            icon={view.paused ? <Play className="size-4" /> : <Pause className="size-4" />}
            onClick={() => setView({ ...view, paused: !view.paused })}
          />
          <Menu
            trigger={
              <button
                type="button"
                aria-label={t('View')}
                className="grid size-8 place-items-center rounded-md hover:bg-raise"
              >
                <Ellipsis className="size-4" />
              </button>
            }
            items={[
              narrow && { label: t('Search'), onClick: () => setSeek(true) },
              narrow && '-',
              ...(['all', 'warn', 'error'] as const).map((level) => ({
                label: { all: t('Everything'), warn: t('Warnings'), error: t('Errors') }[level],
                checked: view.level === level,
                onClick: () => setView({ ...view, level }),
              })),
              '-',
              {
                label: t('Times'),
                checked: view.times,
                onClick: () => setView({ ...view, times: !view.times }),
              },
              '-',
              { label: t('Copy everything'), onClick: () => void copy(handle.current?.copy() ?? '') },
              {
                label: t('Clear'),
                onClick: () => {
                  buffer.current = []
                  handle.current?.clear()
                },
              },
            ]}
          />
        </span>
      </div>
      <Sharing pane={pane.id} />
      <div className="relative min-h-0 flex-1">
        <TerminalView
          handle={handle}
          buffer={buffer}
          view={view}
          visible={visible}
          onScroll={setEnd}
          onTerm={(x) => attach(pane.id, x, (c) => typing.get(pane.id)?.(c), true)}
        />
        {!end && (
          <Button
            size="sm"
            className="absolute end-5 bottom-3 shadow-float"
            icon={<ArrowDown className="size-4" />}
            onClick={() => handle.current?.bottom()}
          >
            {t('To the end')}
          </Button>
        )}
        {view.paused && (
          <p className="absolute start-1/2 top-2 -translate-x-1/2 rounded-md border bg-panel px-2 py-0.5 text-sm shadow-float">
            {t('Paused')}
          </p>
        )}
      </div>
      {error ? (
        <div role="alert" className="flex flex-none items-center gap-3 border-t bg-panel px-4 py-2.5">
          <p className="min-w-0 flex-1">{errorText(error)}</p>
          <Button size="sm" variant="primary" onClick={() => setRound(round + 1)}>
            {t('Connect again')}
          </Button>
        </div>
      ) : (
        <div className="flex flex-none items-center gap-2 border-t bg-panel p-2">
          <form
            className={hunt ? 'hidden' : 'relative flex min-w-0 flex-1 gap-2'}
            onSubmit={(e) => {
              e.preventDefault()
              const c = text.trim()
              if (!c) return
              run(c)
              setText('')
              handle.current?.bottom()
            }}
          >
            {sug.list.length > 0 && (
              <ul
                id="cmd"
                role="listbox"
                aria-label={t('Suggestions')}
                className="absolute start-0 bottom-full z-10 mb-1 max-h-60 min-w-60 max-w-full overflow-y-auto rounded-lg border bg-panel p-1 shadow-float"
              >
                {sug.list.map((x, i) => (
                  <li
                    key={x.text}
                    id={`cmd-${i}`}
                    role="option"
                    aria-selected={i === pick}
                    onPointerDown={(e) => {
                      e.preventDefault()
                      putSug(i)
                    }}
                    className={clsx(
                      'flex min-h-8 items-center gap-4 rounded-md px-2 font-mono text-sm',
                      i === pick ? 'bg-raise' : 'hover:bg-raise',
                    )}
                  >
                    <span className="min-w-0 flex-1 truncate">{x.text}</span>
                    {x.hint && <span className="truncate font-sans text-dim">{x.hint}</span>}
                  </li>
                ))}
              </ul>
            )}
            <Input
              ref={input}
              role="combobox"
              aria-expanded={sug.list.length > 0}
              aria-controls="cmd"
              aria-activedescendant={pick >= 0 ? `cmd-${pick}` : undefined}
              aria-label={t('Command')}
              placeholder={t('Type a command')}
              className="font-mono"
              autoComplete="off"
              spellCheck={false}
              value={text}
              onChange={(e) => setText(e.target.value)}
              onKeyDown={(e) => {
                const h = history.current
                const open = sug.list.length > 0
                if (e.key === 'Tab' && open && !e.shiftKey) {
                  e.preventDefault()
                  return putSug(Math.max(0, pick))
                }
                if (e.key === 'Enter' && pick >= 0) {
                  e.preventDefault()
                  return putSug(pick)
                }
                if (e.key === 'Escape' && open) {
                  e.preventDefault()
                  return setPick(-1)
                }
                if (e.key === 'ArrowDown' && open && h.at < 0) {
                  e.preventDefault()
                  return setPick((pick + 1) % sug.list.length)
                }
                if (e.key === 'ArrowUp' && pick >= 0) {
                  e.preventDefault()
                  return setPick(pick - 1)
                }
                if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
                e.preventDefault()
                if (h.at < 0) h.draft = text
                h.at = Math.max(-1, Math.min(h.list.length - 1, h.at + (e.key === 'ArrowUp' ? 1 : -1)))
                setText(h.at < 0 ? h.draft : h.list[h.at]!)
              }}
            />
            <Button type="submit" aria-label={t('Send')} icon={<Send className="size-4" />} />
          </form>
          <span
            className={!narrow ? 'relative w-44 max-lg:w-32' : hunt ? 'relative min-w-0 flex-1' : 'hidden'}
          >
            <Search
              aria-hidden
              className="pointer-events-none absolute start-2.5 top-1/2 size-4 -translate-y-1/2 text-dim"
            />
            <Input
              aria-label={t('Search in the console')}
              placeholder={t('Search')}
              className="ps-8!"
              value={query}
              onChange={(e) => {
                setQuery(e.target.value)
                handle.current?.search(e.target.value)
              }}
              onKeyDown={(e) => e.key === 'Enter' && handle.current?.search(query, !e.shiftKey)}
            />
          </span>
          {query && (
            <>
              <IconButton
                size="sm"
                label={t('Previous match')}
                icon={<ChevronUp className="size-4" />}
                onClick={() => handle.current?.search(query, true)}
              />
              <IconButton
                size="sm"
                label={t('Next match')}
                icon={<ChevronDown className="size-4" />}
                onClick={() => handle.current?.search(query)}
              />
            </>
          )}
          {hunt && (
            <IconButton
              size="sm"
              label={t('Close')}
              icon={<X className="size-4" />}
              onClick={() => {
                setSeek(false)
                setQuery('')
                handle.current?.search('')
              }}
            />
          )}
        </div>
      )}
    </div>
  )
}
/** Start, restart and stop. Killing sits behind stop, for when nothing else helps. */
/** The same as menu entries, for a phone where the buttons leave no room for the name */
export function powerItems(panel: string, id: string, state: string, vm = false): MenuItem[] {
  const item = (action: string, label: string, icon: React.ReactNode) => ({
    label,
    icon,
    onClick: () =>
      void call('power', { panel, vm, id, action }).catch((e) => toast(errorText(e), { bad: true })),
  })
  if (!isOn(state)) return [item('start', t('Start'), <Play />)]
  return [
    item('restart', t('Restart'), <RotateCw />),
    state === 'stopping' ? item('kill', t('Kill'), <Square />) : item('stop', t('Stop'), <Square />),
  ]
}
/** One action for many servers and machines at once. Those that fail are named, the others go on. */
export async function powerAll(
  list: { panel: string; id: string; name: string; vm: boolean }[],
  action: string,
): Promise<void> {
  const failed = await Promise.all(
    list.map(({ name, ...x }) =>
      call('power', { ...x, action }).then(
        () => null,
        (e) => `${name}: ${errorText(e)}`,
      ),
    ),
  )
  const bad = failed.filter((x) => x !== null)
  if (bad.length) toast(bad.slice(0, 3).join('\n'), { bad: true })
}
export function Power({
  panel,
  id,
  state,
  vm = false,
}: {
  panel: string
  id: string
  state: string
  vm?: boolean
}) {
  const [busy, setBusy] = useState<string | null>(null)
  const go = async (action: string) => {
    setBusy(action)
    try {
      await call('power', { panel, vm, id, action })
    } catch (e) {
      toast(errorText(e), { bad: true })
    }
    setBusy(null)
  }
  const on = isOn(state)
  const button = (action: string, label: string, icon: React.ReactNode) => (
    <IconButton
      size="sm"
      label={label}
      disabled={!!busy}
      icon={icon}
      onClick={(e: React.MouseEvent) => {
        e.stopPropagation()
        void go(action)
      }}
    />
  )
  return (
    <span className="flex items-center" onPointerDown={(e) => e.stopPropagation()}>
      {!on && button('start', t('Start'), <Play className="size-4" />)}
      {on && button('restart', t('Restart'), <RotateCw className="size-4" />)}
      {on &&
        (state === 'stopping'
          ? button('kill', t('Kill'), <Square className="size-4 fill-current text-bad" />)
          : button('stop', t('Stop'), <Square className="size-4" />))}
    </span>
  )
}
