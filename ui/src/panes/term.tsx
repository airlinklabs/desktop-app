import { readText, writeText } from '@tauri-apps/plugin-clipboard-manager'
import { FitAddon } from '@xterm/addon-fit'
import { SearchAddon } from '@xterm/addon-search'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { Terminal } from '@xterm/xterm'
import { t } from '../panel/lib/i18n.ts'
import { isLight, useMode } from '../panel/lib/prefs.ts'
import {
  Button,
  ContextMenu,
  confirm,
  errorText,
  IconButton,
  Input,
  toast,
  toastError,
} from '../panel/ui/core.tsx'
import { drawFast, redrawLetters } from '../panel/ui/gl.ts'
import { dark, light } from '../panel/ui/terminal.tsx'
import '@xterm/xterm/css/xterm.css'
import { ChevronDown, ChevronUp, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { placeName, questions, saved } from '../lib/core.ts'
import { type Cargo, copy as send, useDrop } from '../lib/drag.ts'
import { call, codeOf, failure, openTerminal, type Target } from '../lib/ipc.ts'
import { quoted } from '../lib/path.ts'
import { isPhone, isTouch, useTouch } from '../lib/phone.ts'
import { getLocal, setLocal, useLocal } from '../lib/prefs.ts'
import { attach, start as share } from '../lib/share.ts'
import type { Pane } from '../lib/tabs.ts'
import { Sharing } from './sharing.tsx'
import { fingers, KeyRow, keyboard, type Mods, modded } from './touch.tsx'

/** Smaller letters of a shared terminal cannot be read on a phone. Then only a part of it is on the screen. */
const READABLE = 10
const mac = navigator.platform.startsWith('Mac')
/** Terminals that take text from elsewhere, for example snippets. */
export const typing = new Map<string, (text: string) => void>()

const colors = () => ({
  ...(isLight() ? light : dark),
  cursor: isLight() ? light.foreground! : dark.foreground!,
  cursorAccent: isLight() ? light.background! : dark.background!,
})
type State =
  { t: 'connecting' | 'asked' } | { t: 'open' } | { t: 'closed'; error?: unknown; code?: number | null }

export function TermPane({ pane, active, visible }: { pane: Pane; active: boolean; visible: boolean }) {
  const content = pane.content as Extract<Pane['content'], { type: 'term' }>
  const target = content.target
  const guest = target.kind === 'guest'
  const [may, setMay] = useState(false)
  const touch = useTouch()
  const mods = useRef<Mods>({ ctrl: false, alt: false })
  const [, draw] = useState(0)
  const setMods = (m: Mods) => {
    mods.current = m
    draw((n) => n + 1)
  }
  const box = useRef<HTMLDivElement>(null)
  const term = useRef<Terminal | null>(null)
  const fit = useRef<() => void>(() => {})
  const draws = useRef<(visible: boolean) => void>(() => {})
  const find = useRef<SearchAddon | null>(null)
  const session = useRef<string | null>(null)
  const connect = useRef<() => void>(() => {})
  /** What the keyboard of the phone wrote so far is no longer the end of the line. */
  const endLine = useRef(() => {})
  const toShell = useRef<(data: string) => void>(() => {})
  const paste = useRef<(text?: string) => Promise<void>>(async () => {})
  const [state, setState] = useState<State>({ t: 'connecting' })
  const [query, setQuery] = useState<string | null>(null)
  const prefs = useLocal()
  const mode = useMode()

  useEffect(() => {
    // Android has none of the usual fonts for terminals, only others under their names.
    const family = getComputedStyle(document.documentElement).getPropertyValue(
      isPhone ? '--font-mono' : '--font-console',
    )
    const x = new Terminal({
      theme: colors(),
      fontFamily: family,
      fontSize: getLocal().fontSize,
      lineHeight: 1.2,
      cursorStyle: getLocal().cursor,
      cursorBlink: getLocal().blink,
      scrollback: 20_000,
      minimumContrastRatio: 4.5,
      allowProposedApi: true,
      macOptionIsMeta: false,
      // Links with another text than their address could lead anywhere, so the address is shown first.
      linkHandler: {
        activate: async (_, uri) => {
          if (await confirm({ title: t('Open this link?'), body: uri, action: t('Open') }))
            void call('open_url', { url: uri }).catch((e) => toast(errorText(e), { bad: true }))
        },
      },
    })
    const f = new FitAddon()
    const s = new SearchAddon({ highlightLimit: 500 })
    x.loadAddon(f)
    x.loadAddon(s)
    x.loadAddon(
      new WebLinksAddon((e, uri) => {
        if (e.ctrlKey || e.metaKey) void call('open_url', { url: uri }).catch(() => {})
      }),
    )
    x.open(box.current!)
    draws.current = drawFast(x)
    term.current = x
    find.current = s
    // The size of a shared terminal belongs to the other side. If it is larger than the phone, the cursor stays in
    // view until somebody looks elsewhere.
    let elsewhere = false
    const follow = () => {
      const el = box.current
      const own = el?.querySelector('.xterm-screen')
      if (!guest || elsewhere || !el || !own?.clientWidth) return
      const [w, h] = [own.clientWidth / x.cols, own.clientHeight / x.rows]
      const near = (now: number, room: number, at: number, step: number) =>
        at < now ? Math.max(0, at - step) : at + step > now + room ? at + step - room : now
      el.scrollLeft = near(el.scrollLeft, el.clientWidth, x.buffer.active.cursorX * w, w * 4)
      el.scrollTop = near(el.scrollTop, el.clientHeight, x.buffer.active.cursorY * h, h * 2)
    }
    fit.current = () => {
      // A hidden terminal has no size. It keeps the last one.
      if (!box.current?.offsetWidth || !box.current.offsetHeight) return
      if (!guest) return f.fit()
      // The size belongs to the one who shares, so the letters have to fit.
      const own = box.current.querySelector('.xterm-screen')
      if (!own?.clientWidth || !own.clientHeight) return
      const by = Math.min(
        (box.current.offsetWidth - 24) / own.clientWidth,
        (box.current.offsetHeight - 16) / own.clientHeight,
      )
      const whole = Math.floor(x.options.fontSize! * by * 2) / 2
      const mine = getLocal().fontSize
      const next = isTouch() && whole < READABLE ? mine : Math.max(5, Math.min(mine, whole))
      if (next !== x.options.fontSize) x.options.fontSize = next
      requestAnimationFrame(() => {
        // The box of the terminal is as large as its picture, so there is something to move.
        const { clientWidth: w, clientHeight: h } = box.current?.querySelector('.xterm-screen') ?? {}
        if (!w || !h || !x.element) return
        x.element.style.width = `max(100%, ${w + 20}px)`
        x.element.style.height = `max(100%, ${h + 12}px)`
        follow()
      })
    }
    fit.current()
    let gone = false
    let still = () => {}
    // The font arrives later than the page.
    void document.fonts.load(`13px ${family}`).then(() => {
      if (gone) return
      // Measures again only if something changes.
      x.options.fontFamily = `${family}, monospace`
      redrawLetters()
      fit.current()
    })

    const write = (data: string) => {
      const id = session.current
      const m = mods.current
      if (m.ctrl || m.alt) {
        data = modded(data, m)
        setMods({ ctrl: false, alt: false })
      }
      if (id) void call('term_send', { id, data }).catch(() => {})
    }
    paste.current = async (given) => {
      const text = given ?? (await readText().catch(() => ''))
      if (!text) return
      // Without bracketed paste every line would run at once.
      const lines = text.trimEnd().split('\n').length
      if (lines > 1 && !x.modes.bracketedPasteMode) {
        const ok = await confirm({
          title: t('Paste {n} lines?', { n: lines }),
          body: t('Each line may run as a command at once.'),
          action: t('Paste'),
        })
        if (!ok) return
      }
      x.paste(text)
      x.focus()
    }
    toShell.current = write
    let round = 0
    const open = async () => {
      const mine = ++round
      session.current = null
      setState({ t: 'connecting' })
      let id = ''
      let live = target.kind === 'local' || target.kind === 'host'
      try {
        id = await openTerminal(
          target,
          { cols: x.cols, rows: x.rows },
          {
            data(b) {
              if (gone || mine !== round) return
              x.write(b, () => {
                const s = session.current ?? id
                if (s) void call('term_drawn', { id: s, bytes: b.length })
                else early += b.length
              })
            },
            note(n) {
              if (gone || mine !== round) return
              if (n.t === 'live') {
                live = true
                if (guest) setState({ t: 'open' })
              }
              if (n.t === 'asked') setState({ t: n.t })
              if (n.t === 'write') setMay(n.on)
              if (n.t === 'fresh') x.reset()
              if (n.t === 'size') {
                x.resize(n.cols, n.rows)
                requestAnimationFrame(() => fit.current())
              }
              if (n.t !== 'closed') return
              session.current = null
              ended = true
              // Leaving a shell on purpose needs no explanation.
              setState({ t: 'closed', error: n.error ? failure(n.error) : undefined, code: n.code })
            },
          },
        )
      } catch (error) {
        if (!gone && mine === round) setState({ t: 'closed', error })
        return
      }
      if (gone || mine !== round) return void call('term_close', { id })
      if (ended) return
      session.current = id
      if (early) void call('term_drawn', { id, bytes: early })
      if (guest) return
      setState({ t: 'open' })
      void call('term_size', { id, cols: x.cols, rows: x.rows }).catch(() => {})
      if (content.run && live) write(`${content.run}\r`)
    }
    let early = 0
    let ended = false
    connect.current = () => {
      early = 0
      ended = false
      x.write('\x1b[0m\x1b[?1049l\x1b[?25h')
      void open()
    }
    void open()

    x.onData((data) => {
      elsewhere = false
      follow()
      write(data)
    })
    x.onBinary(write)
    x.onResize(({ cols, rows }) => {
      if (session.current) void call('term_size', { id: session.current, cols, rows }).catch(() => {})
    })
    x.onSelectionChange(() => {
      if (getLocal().copySelect && x.hasSelection()) void writeText(x.getSelection())
    })
    x.attachCustomKeyEventHandler((e) => {
      if (e.type !== 'keydown') return true
      const main = mac ? e.metaKey : e.ctrlKey && e.shiftKey
      const k = e.key.toLowerCase()
      if (main && k === 'c') {
        if (x.hasSelection()) void writeText(x.getSelection())
        e.preventDefault()
        return false
      }
      // Ctrl+C with a selection copies, as people expect it. The next one interrupts again.
      if (!mac && e.ctrlKey && !e.shiftKey && !e.altKey && k === 'c' && x.hasSelection()) {
        void writeText(x.getSelection())
        x.clearSelection()
        e.preventDefault()
        return false
      }
      if (main && k === 'v') {
        e.preventDefault()
        void paste.current()
        return false
      }
      if (main && k === 'f') {
        e.preventDefault()
        setQuery((q) => q ?? '')
        return false
      }
      // Shortcuts of the app
      return !(
        (e.ctrlKey || e.metaKey) &&
        ((k === 'k' && e.metaKey) || k === 'tab' || (e.shiftKey && 'ptw'.includes(k)))
      )
    })
    if (isTouch()) {
      endLine.current = keyboard(box.current!, x)
      still = fingers(box.current!, x, write, {
        size: () => getLocal().fontSize,
        set: (n) => setLocal({ fontSize: Math.max(8, Math.min(28, n)) }),
        moved: () => {
          elsewhere = true
        },
      })
    }
    x.onCursorMove(follow)
    const unshare = guest ? () => {} : attach(pane.id, x, write)
    typing.set(pane.id, (text) => {
      x.focus()
      write(text)
    })
    const see = new ResizeObserver(() => fit.current())
    see.observe(box.current!)
    return () => {
      gone = true
      still()
      unshare()
      see.disconnect()
      typing.delete(pane.id)
      if (session.current) void call('term_close', { id: session.current })
      x.dispose()
    }
  }, [])

  useEffect(() => {
    const x = term.current!
    x.options.theme = colors()
    if (!guest) x.options.fontSize = prefs.fontSize
    x.options.cursorStyle = prefs.cursor
    x.options.cursorBlink = prefs.blink
    fit.current()
  }, [mode, prefs])
  useEffect(() => {
    draws.current(visible)
    if (!visible) return
    fit.current()
    // On a phone the keyboard only comes when somebody touches the terminal.
    if (active && query === null && !isTouch()) term.current?.focus()
  }, [visible, active])

  // A question took the focus while connecting. Once it is answered, typing goes to the shell again.
  const asked = questions.use().length
  useEffect(() => {
    if (!visible || !active || asked || state.t !== 'open') return
    const later = setTimeout(() => query === null && !isTouch() && term.current?.focus(), 60)
    return () => clearTimeout(later)
  }, [state.t, asked])

  const drop = useDrop({
    into: () => null,
    drop: async (c: Cargo) => {
      if (target.kind === 'local' && c.place.kind === 'local')
        return typing.get(pane.id)?.(`${c.paths.map(quoted).join(' ')} `)
      if (target.kind !== 'host') return void toast(t('This terminal cannot take files.'), { bad: true })
      // The folder of the shell is unknown, so files go to where the login starts.
      try {
        const place = { kind: 'host', id: target.id } as const
        const dir = await call<string>('fs_home', { place })
        await send(c, { place, dir }, false)
        toast(t('Copying to {folder} on {name}', { folder: dir, name: placeName(place) }))
      } catch (e) {
        toast(errorText(e), { bad: true })
      }
    },
  })
  const search = (q: string, back?: boolean) => {
    const o = {
      decorations: {
        matchOverviewRuler: '#7a5b14',
        activeMatchColorOverviewRuler: '#b8860b',
        matchBackground: '#7a5b14',
        activeMatchBackground: '#b8860b',
      },
      incremental: !back,
    }
    if (q) back ? find.current?.findPrevious(q, o) : find.current?.findNext(q, o)
    else find.current?.clearDecorations()
  }
  const key = (k: string) => (mac ? `⌘${k}` : `Ctrl+Shift+${k}`)
  const hint = (text: string, k: string) => (
    <span className="flex justify-between gap-6">
      {text} <span className="text-dim">{key(k)}</span>
    </span>
  )
  return (
    <div ref={drop} className="relative flex h-full min-h-0 flex-col bg-term">
      <Sharing pane={pane.id} />
      {guest && state.t === 'open' && (
        <p role="status" className="flex-none border-b border-info bg-info/15 px-3 py-1.5 text-sm">
          {may
            ? t('Terminal of somebody else. You may type, and they see everything.')
            : t('Terminal of somebody else. You can only look.')}
        </p>
      )}
      {query !== null && (
        <form
          className="absolute end-4 top-2 z-10 flex items-center gap-1 rounded-lg border bg-panel p-1.5 shadow-float"
          onSubmit={(e) => {
            e.preventDefault()
            search(query)
          }}
        >
          <Input
            autoFocus
            aria-label={t('Search')}
            placeholder={t('Search')}
            className="w-52"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value)
              search(e.target.value)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') {
                // Otherwise the terminal, which has the focus next, sends it to the shell.
                e.preventDefault()
                setQuery(null)
                search('')
                term.current?.focus()
              }
              if (e.key === 'Enter' && e.shiftKey) {
                e.preventDefault()
                search(query, true)
              }
            }}
          />
          <IconButton
            size="sm"
            label={t('Previous match')}
            icon={<ChevronUp className="size-4" />}
            onClick={() => search(query, true)}
          />
          <IconButton
            size="sm"
            label={t('Next match')}
            icon={<ChevronDown className="size-4" />}
            onClick={() => search(query)}
          />
          <IconButton
            size="sm"
            label={t('Close')}
            icon={<X className="size-4" />}
            onClick={() => {
              setQuery(null)
              search('')
              term.current?.focus()
            }}
          />
        </form>
      )}
      <ContextMenu
        className="min-h-0 flex-1"
        items={[
          { label: hint(t('Copy'), 'C'), onClick: () => void writeText(term.current!.getSelection()) },
          { label: hint(t('Paste'), 'V'), onClick: () => void paste.current() },
          { label: t('Select all'), onClick: () => term.current!.selectAll() },
          '-',
          { label: hint(t('Search'), 'F'), onClick: () => setQuery('') },
          { label: t('Clear'), onClick: () => term.current!.clear() },
          !guest && {
            label: t('Share this terminal'),
            onClick: () => void share(pane.id).catch(toastError),
          },
          '-',
          {
            label: t('Larger text'),
            onClick: () => setLocal({ fontSize: Math.min(28, prefs.fontSize + 1) }),
          },
          {
            label: t('Smaller text'),
            onClick: () => setLocal({ fontSize: Math.max(8, prefs.fontSize - 1) }),
          },
        ]}
      >
        <div ref={box} className="h-full w-full overflow-hidden" />
      </ContextMenu>
      {state.t === 'connecting' && (
        <p role="status" className="late pointer-events-none absolute inset-x-0 top-1/3 text-center text-dim">
          {t('Connecting to {name}…', { name: pane.title })}
        </p>
      )}
      {state.t === 'asked' && (
        <p role="status" className="pointer-events-none absolute inset-x-0 top-1/3 text-center text-dim">
          {t('Waiting for the other person to agree…')}
        </p>
      )}
      {touch && (!guest || may) && state.t === 'open' && (
        <KeyRow
          term={() => term.current}
          type={(d) => {
            term.current?.focus()
            endLine.current()
            toShell.current(d)
          }}
          mods={{ current: mods.current, set: setMods }}
          paste={() => void paste.current()}
        />
      )}
      {state.t === 'closed' && (
        <Closed
          state={state}
          target={target}
          again={() => {
            connect.current()
            term.current?.focus()
          }}
        />
      )}
    </div>
  )
}
function Closed({
  state,
  target,
  again,
}: {
  state: Extract<State, { t: 'closed' }>
  target: Target
  again: () => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const code = codeOf(state.error)
  const [busy, setBusy] = useState(false)
  useEffect(() => box.current?.querySelector('button')?.focus(), [])
  const vm = code === 'vm_no_ssh' && target.kind === 'host'
  return (
    <div
      ref={box}
      className="flex flex-none flex-wrap items-center gap-3 border-t bg-panel px-4 py-2.5"
      role="alert"
    >
      <div className="min-w-0 flex-1 basis-60">
        <p>
          {state.error
            ? errorText(state.error)
            : state.code
              ? t('Ended with exit code {code}', { code: state.code })
              : t('Ended')}
        </p>
        {!!(state.error as any)?.params?.detail && code !== 'cancelled' && (
          <p className="selectable truncate font-mono text-xs text-dim">
            {(state.error as any).params.detail}
          </p>
        )}
      </div>
      {vm ? (
        <Button
          variant="primary"
          size="sm"
          busy={busy}
          onClick={async () => {
            setBusy(true)
            try {
              await openSsh(target.id)
              again()
            } catch (e) {
              toast(errorText(e), { bad: true })
            }
            setBusy(false)
          }}
        >
          {t('Open a port for SSH')}
        </Button>
      ) : (
        <Button variant="primary" size="sm" onClick={again}>
          {t('Connect again')}
        </Button>
      )}
    </div>
  )
}
async function openSsh(host: string) {
  const l = saved.get().hosts.find((h) => h.id === host)?.link
  if (l) await call('vm_open_ssh', { panel: l.panel, vm: l.vm })
}
