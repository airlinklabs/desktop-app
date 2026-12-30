import { Keyboard, Maximize, RotateCw } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { call, type Note, openScreen, sendScreen } from '../lib/ipc.ts'
import { isPhone } from '../lib/phone.ts'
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
  send: (data: ArrayBuffer) => void
  close: () => void
  constructor(send: (data: ArrayBuffer) => void, close: () => void) {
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

export function ScreenPane({ pane, visible }: { pane: Pane; active: boolean; visible: boolean }) {
  const { panel, vm } = pane.content as Extract<Pane['content'], { type: 'screen' }>
  const box = useRef<HTMLDivElement>(null)
  const rfb = useRef<any>(null)
  const [state, setState] = useState<'connecting' | 'on' | 'off'>('connecting')
  const [error, setError] = useState<string | null>(null)
  const [held, setHeld] = useState<number[]>([])
  const [typing, setTyping] = useState<string | null>(null)
  const [n, again] = useState(0)

  useEffect(() => {
    let gone = false
    let id: string | null = null
    const queue: ArrayBuffer[] = []
    setState('connecting')
    setError(null)
    setHeld([])
    const bridge = new Bridge(
      (data) => {
        if (id) void sendScreen(id, data)
        else queue.push(data)
      },
      () => {
        if (id) void call('term_close', { id })
      },
    )
    let r: any = null
    void import('@novnc/novnc').then(({ default: RFB }) => {
      if (gone || !box.current) return
      r = new RFB(box.current, bridge as unknown as WebSocket)
      r.scaleViewport = true
      r.background = '#000'
      r.addEventListener('connect', () => !gone && setState('on'))
      r.addEventListener('disconnect', () => {
        if (!gone) setState('off')
      })
      rfb.current = r
    })
    const note = (m: Note) => {
      if (m.t === 'live') {
        bridge.readyState = 1 // OPEN
        bridge.onopen()
        // Anything typed before the relay was ready.
        for (const b of queue) bridge.send(b)
        queue.length = 0
      } else if (m.t === 'closed') {
        bridge.readyState = 3 // CLOSED
        if (m.error) setError(errorText(m.error))
        bridge.onclose()
      }
    }
    void openScreen(panel, vm, {
      data: (b) => {
        bridge.onmessage({ data: b })
        if (id) void call('term_drawn', { id, bytes: b.byteLength })
      },
      note,
    })
      .then((got) => {
        id = got
        for (const b of queue) void sendScreen(got, b)
        queue.length = 0
      })
      .catch((e) => {
        if (!gone) setError(errorText(e))
        setState('off')
      })
    return () => {
      gone = true
      rfb.current = null
      r?.disconnect()
    }
  }, [panel, vm, n])

  const tap = (keysym: number, code: string) => {
    const r = rfb.current
    if (!r) return
    r.focus()
    r.sendKey(keysym, code)
  }
  const toggle = (keysym: number, code: string) => {
    const r = rfb.current
    if (!r) return
    r.focus()
    const down = !held.includes(keysym)
    r.sendKey(keysym, code, down)
    setHeld(down ? [...held, keysym] : held.filter((k) => k !== keysym))
  }
  const typeText = async (s: string) => {
    const r = rfb.current
    if (!s || !r) return
    r.focus()
    for (const c of s) {
      const code = c.codePointAt(0)!
      const shift = /[A-Z~!@#$%^&*()_+{}|:"<>?]/.test(c)
      if (shift) r.sendKey(0xffe1, 'ShiftLeft', true)
      r.sendKey(code < 0x100 ? code : 0x1000000 + code, null)
      if (shift) r.sendKey(0xffe1, 'ShiftLeft', false)
      await new Promise((done) => setTimeout(done, 15))
    }
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col bg-black">
      <div className="flex flex-none flex-wrap items-center gap-2 border-b bg-panel px-3 py-2">
        <Button size="sm" onClick={() => rfb.current?.sendCtrlAltDel()}>
          Ctrl Alt Del
        </Button>
        <Button size="sm" icon={<Keyboard className="size-4" />} onClick={() => setTyping('')}>
          {t('Type text')}
        </Button>
        <span className="flex-1" />
        <IconButton
          size="sm"
          label={t('Full screen')}
          icon={<Maximize className="size-4" />}
          onClick={() => void box.current?.requestFullscreen()}
        />
        {state === 'off' && (
          <IconButton
            size="sm"
            label={t('Connect again')}
            icon={<RotateCw className="size-4" />}
            onClick={() => again(n + 1)}
          />
        )}
      </div>
      <div className="relative min-h-0 flex-1">
        <div ref={box} className="absolute inset-0" />
        {state !== 'on' && (
          <div className="absolute inset-0 grid place-items-center p-6 text-center text-sm text-dim">
            {state === 'connecting'
              ? t('Connecting to the screen…')
              : (error ?? t('The connection has ended.'))}
          </div>
        )}
      </div>
      {isPhone && visible && state === 'on' && (
        <div className="flex flex-none flex-wrap gap-1.5 border-t bg-panel px-2 py-2">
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
      onClick={onClick}
    >
      {children}
    </button>
  )
}
