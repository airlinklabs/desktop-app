import { Keyboard, Maximize, RotateCw, ZoomIn, ZoomOut } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { call, codeOf, failure, openScreen, sendScreen } from '../lib/ipc.ts'
import { isPhone, useTouch } from '../lib/phone.ts'
import type { Pane } from '../lib/tabs.ts'
import { t } from '../panel/lib/i18n.ts'
import { Button, Dialog, errorText, Field, Form, IconButton, Input } from '../panel/ui/core.tsx'

/** A thing with the shape of a WebSocket, so noVNC can talk through our relay instead of its own socket. */
class Bridge {
  binaryType = 'arraybuffer'
  protocol = ''
  readyState = 0 // CONNECTING, like WebSocket
  onopen: () => void = () => {}
  onmessage: (e: { data: ArrayBuffer }) => void = () => {}
  onclose: (e?: unknown) => void = () => {}
  onerror: (e?: unknown) => void = () => {}
  send: (data: Uint8Array) => void
  close: () => void
  constructor(send: (data: Uint8Array) => void, close: () => void) {
    this.send = send
    this.close = close
  }
}

// The X11 key numbers that a phone keyboard does not have.
const CTRL = 0xffe3
const ALT = 0xffe9
const keys: [number, string, string][] = [
  [0xff1b, 'Escape', 'Esc'],
  [0xff09, 'Tab', 'Tab'],
  [0xff51, 'ArrowLeft', '←'],
  [0xff52, 'ArrowUp', '↑'],
  [0xff54, 'ArrowDown', '↓'],
  [0xff53, 'ArrowRight', '→'],
  [0xff50, 'Home', 'Home'],
  [0xff57, 'End', 'End'],
  [0xff55, 'PageUp', 'PgUp'],
  [0xff56, 'PageDown', 'PgDn'],
]

/** Characters before the cursor of the hidden field, so that a phone keyboard has something to delete. */
const FILL = '_'.repeat(50)
/** Worth another try without being asked, for example after a phone changed from Wi-Fi to mobile data. */
const passing = ['connection_lost', 'panel_unreachable', 'panel_unavailable', 'timeout']

export function ScreenPane({ pane, active, visible }: { pane: Pane; active: boolean; visible: boolean }) {
  const { panel, vm } = pane.content as Extract<Pane['content'], { type: 'screen' }>
  const touch = useTouch()
  const box = useRef<HTMLDivElement>(null)
  const field = useRef<HTMLTextAreaElement>(null)
  const wrote = useRef(FILL)
  const rfb = useRef<any>(null)
  const tries = useRef(0)
  const [state, setState] = useState<'connecting' | 'on' | 'off'>('connecting')
  const [error, setError] = useState<string | null>(null)
  const [held, setHeld] = useState<number[]>([])
  const [large, setLarge] = useState(false)
  const [typing, setTyping] = useState<string | null>(null)
  const [n, again] = useState(0)

  useEffect(() => {
    let gone = false
    let id: string | null = null
    let r: any = null
    let retry: ReturnType<typeof setTimeout> | undefined
    let early = 0
    let ended = false
    setState('connecting')
    setError(null)
    setHeld([])
    // One after the other: calls that run at the same time could arrive in another order.
    let queue: Uint8Array[] = []
    let sending = false
    const flush = async () => {
      if (sending || !id) return
      sending = true
      while (queue.length && !ended) {
        const all = new Uint8Array(queue.reduce((sum, b) => sum + b.length, 0))
        let at = 0
        for (const b of queue) {
          all.set(b, at)
          at += b.length
        }
        queue = []
        await sendScreen(id, all).catch(() => {})
      }
      sending = false
    }
    const bridge = new Bridge(
      (data) => {
        // noVNC uses its buffer again, so this has to be a copy.
        queue.push(data.slice())
        void flush()
      },
      () => {
        if (!ended) bridge.onclose({})
        ended = true
        bridge.readyState = 3
        if (id) void call('term_close', { id }).catch(() => {})
      },
    )
    const end = (e?: unknown) => {
      if (ended) return
      ended = true
      bridge.readyState = 3
      bridge.onclose({})
      if (gone) return
      setState('off')
      if (e) setError(errorText(e))
      if (passing.includes(codeOf(e) ?? '') && tries.current < 6) {
        setState('connecting')
        retry = setTimeout(() => again((x) => x + 1), 500 * 2 ** tries.current++)
      }
    }
    const start = async () => {
      const { default: RFB } = await import('@novnc/novnc')
      if (gone || !box.current) return
      // The viewer comes first. The machine speaks as soon as the line is open, and nothing of it may get lost.
      r = new RFB(box.current, bridge)
      r.scaleViewport = true
      r.background = 'black'
      r.addEventListener('connect', () => {
        tries.current = 0
        setState('on')
      })
      r.addEventListener('disconnect', () => {
        rfb.current = null
        if (!gone) setState((s) => (s === 'on' ? 'off' : s))
      })
      rfb.current = r
      const got = await openScreen(panel, vm, {
        data(b) {
          if (id) void call('term_drawn', { id, bytes: b.byteLength })
          else early += b.byteLength
          if (!ended) bridge.onmessage({ data: b })
        },
        note(m) {
          if (m.t === 'live' && !ended) {
            bridge.readyState = 1
            bridge.onopen()
          } else if (m.t === 'closed') end(m.error ? failure(m.error) : undefined)
        },
      })
      id = got
      if (gone || ended) return void call('term_close', { id }).catch(() => {})
      if (early) void call('term_drawn', { id, bytes: early })
      void flush()
    }
    start().catch(end)
    return () => {
      gone = true
      clearTimeout(retry)
      rfb.current = null
      r?.disconnect()
      if (id) void call('term_close', { id }).catch(() => {})
    }
  }, [panel, vm, n])

  // Real size on a small display: a finger moves the picture, a tap still clicks.
  useEffect(() => {
    const r = rfb.current
    if (!r) return
    r.scaleViewport = !large
    r.clipViewport = large
    r.dragViewport = large
  }, [large, state])
  useEffect(() => {
    if (visible && active && state === 'on' && !touch) rfb.current?.focus()
  }, [visible, active, state, touch])

  /** Ctrl and Alt count for the next key, like in the terminal. */
  const release = () => {
    for (const k of held) rfb.current?.sendKey(k, k === CTRL ? 'ControlLeft' : 'AltLeft', false)
    if (held.length) setHeld([])
  }
  const tap = (keysym: number, code: string) => {
    rfb.current?.sendKey(keysym, code)
    release()
  }
  const toggle = (keysym: number, code: string) => {
    const down = !held.includes(keysym)
    rfb.current?.sendKey(keysym, code, down)
    setHeld(down ? [...held, keysym] : held.filter((k) => k !== keysym))
  }
  /** The machine sees key presses, so signs on the upper half of a key need Shift like on a real keyboard. */
  const char = (c: string) => {
    const r = rfb.current
    if (!r) return
    if (c === '\n') return r.sendKey(0xff0d, 'Enter')
    const code = c.codePointAt(0)!
    const shift = /[A-Z~!@#$%^&*()_+{}|:"<>?]/.test(c)
    if (shift) r.sendKey(0xffe1, 'ShiftLeft', true)
    r.sendKey(code < 0x100 ? code : 0x1000000 + code, null)
    if (shift) r.sendKey(0xffe1, 'ShiftLeft', false)
  }
  const typeText = async (s: string) => {
    for (const c of s) {
      char(c)
      await new Promise((done) => setTimeout(done, 15))
    }
  }
  const clear = () => {
    wrote.current = FILL
    if (field.current) field.current.value = FILL
  }
  /** Phone keyboards send no keys but change a text, also with suggestions and corrections. */
  const typed = (now: string, composing: boolean) => {
    const old = [...wrote.current]
    const next = [...now]
    let same = 0
    while (same < old.length && same < next.length && old[same] === next[same]) same++
    for (let i = same; i < old.length; i++) rfb.current?.sendKey(0xff08, 'Backspace')
    for (const c of next.slice(same)) char(c)
    wrote.current = now
    if (next.length !== old.length || same < next.length) release()
    if (!composing && (now.endsWith('\n') || now.length < 10 || now.length > 500)) clear()
  }

  return (
    <div className="flex h-full min-h-0 flex-col bg-term">
      <div className="flex flex-none flex-wrap items-center gap-2 border-b bg-panel px-3 py-2">
        <Button size="sm" onClick={() => rfb.current?.sendCtrlAltDel()}>
          Ctrl Alt Del
        </Button>
        <Button size="sm" icon={<Keyboard className="size-4" />} onClick={() => setTyping('')}>
          {t('Type text')}
        </Button>
        <span className="flex-1" />
        {touch && (
          <IconButton
            size="sm"
            label={large ? t('Whole screen') : t('Real size')}
            icon={large ? <ZoomOut className="size-4" /> : <ZoomIn className="size-4" />}
            onClick={() => setLarge(!large)}
          />
        )}
        {!isPhone && (
          <IconButton
            size="sm"
            label={t('Full screen')}
            icon={<Maximize className="size-4" />}
            onClick={() => void box.current?.requestFullscreen()}
          />
        )}
        {state === 'off' && (
          <IconButton
            size="sm"
            label={t('Connect again')}
            icon={<RotateCw className="size-4" />}
            onClick={() => {
              tries.current = 0
              again(n + 1)
            }}
          />
        )}
      </div>
      <div className="relative min-h-0 flex-1">
        <div ref={box} className="absolute inset-0" />
        {touch && (
          <textarea
            ref={field}
            aria-label={t('Keyboard')}
            autoCapitalize="off"
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            defaultValue={FILL}
            className="pointer-events-none absolute bottom-0 start-0 size-px resize-none opacity-0"
            onFocus={(e) => {
              clear()
              e.target.setSelectionRange(FILL.length, FILL.length)
            }}
            onChange={(e) => typed(e.target.value, (e.nativeEvent as InputEvent).isComposing)}
          />
        )}
        {state !== 'on' && (
          <div className="absolute inset-0 grid place-items-center p-6 text-center text-sm text-dim">
            {state === 'connecting'
              ? t('Connecting to the screen…')
              : (error ?? t('The connection has ended.'))}
          </div>
        )}
      </div>
      {touch && visible && state === 'on' && (
        <div className="flex flex-none flex-wrap gap-1.5 border-t bg-panel px-2 py-2">
          <KeyButton
            onClick={() =>
              document.activeElement === field.current ? field.current?.blur() : field.current?.focus()
            }
          >
            <Keyboard aria-label={t('Keyboard')} className="size-4" />
          </KeyButton>
          <KeyButton on={held.includes(CTRL)} onClick={() => toggle(CTRL, 'ControlLeft')}>
            Ctrl
          </KeyButton>
          <KeyButton on={held.includes(ALT)} onClick={() => toggle(ALT, 'AltLeft')}>
            Alt
          </KeyButton>
          {keys.map(([sym, code, label]) => (
            <KeyButton key={code} onClick={() => tap(sym, code)}>
              {label}
            </KeyButton>
          ))}
        </div>
      )}
      {typing !== null && (
        <Dialog open onClose={() => setTyping(null)} title={t('Type text')}>
          <Form
            submit={t('Send')}
            cancel={() => setTyping(null)}
            onSubmit={async () => {
              const s = typing
              setTyping(null)
              await typeText(s)
            }}
          >
            <Field label={t('Text')}>
              <Input autoFocus value={typing} onChange={(e) => setTyping(e.target.value)} />
            </Field>
          </Form>
        </Dialog>
      )}
    </div>
  )
}

function KeyButton({
  children,
  on,
  onClick,
}: {
  children: React.ReactNode
  on?: boolean
  onClick: () => void
}) {
  return (
    <button
      type="button"
      className={`min-w-10 rounded-md border px-2.5 py-2 text-sm ${on ? 'border-brand bg-brand/15 text-brand' : 'bg-raise'}`}
      // The keyboard of the phone stays open.
      onPointerDown={(e) => e.preventDefault()}
      onClick={onClick}
    >
      {children}
    </button>
  )
}
