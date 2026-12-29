import { ClipboardPaste, ScanLine, Share2 } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'
import { change, hostName, saved } from '../lib/core.ts'
import { call, codeOf, type Host } from '../lib/ipc.ts'
import { code } from '../lib/links.ts'
import { guest } from '../lib/open.ts'
import { goPage } from '../lib/page.ts'
import { isPhone, phone } from '../lib/phone.ts'
import { fits, Qr } from '../lib/qr.tsx'
import { Scanner, scanCode } from '../lib/scan.tsx'
import { shares, showing, stop } from '../lib/share.ts'
import { t } from '../panel/lib/i18n.ts'
import {
  Badge,
  Button,
  Code,
  copy,
  Dialog,
  Field,
  Form,
  Input,
  Note,
  store,
  Textarea,
  toast,
  toastError,
} from '../panel/ui/core.tsx'

/**
 * Codes of other devices: `pair` adds one of your own, `watch` shows a shared terminal, `add` holds a host, and
 * `reply` tells a device that was not reached where to call back. See `core/src/peers.rs`.
 */
const kindOf = (text: string) => /^airlink:\/\/(pair|watch|add|reply)\//.exec(text.trim())?.[1] ?? null

export const scan = async () => {
  const c = await scanCode()
  if (c) code.set(c)
}
/** Sends a text with whatever the phone offers, or puts it into the clipboard. */
export const Send = ({ text, label }: { text: string; label: string }) => (
  <Button
    icon={isPhone ? <Share2 className="size-4" /> : null}
    onClick={() => (isPhone ? void phone('share', { text }).catch(toastError) : void copy(text))}
  >
    {label}
  </Button>
)

export function Codes() {
  const c = code.use()
  const host = sharing.use()
  const pane = showing.use()
  const all = shares.use()
  const share = pane ? all[pane] : undefined
  return (
    <>
      {c !== null && <Inner key={c} text={c} close={() => code.set(null)} />}
      {host && <ShareHost host={host} close={() => sharing.set(null)} />}
      {share && pane && <ShareTerm pane={pane} text={share.code} />}
      <Scanner />
    </>
  )
}
function Inner({ text, close }: { text: string; close: () => void }) {
  const kind = kindOf(text)
  if (kind === 'pair') return <Pair text={text} close={close} />
  if (kind === 'watch')
    return (
      <Dialog open onClose={close} title={t('Look at a shared terminal?')}>
        <Form
          submit={t('Open')}
          cancel={close}
          onSubmit={async () => {
            close()
            guest(text)
          }}
        >
          <p>{t('You see what the other person does there. They decide whether you may type.')}</p>
          <p className="text-sm text-dim">{t('Never enter your own passwords there.')}</p>
        </Form>
      </Dialog>
    )
  if (kind === 'add') return <Take text={text} close={close} />
  if (kind === 'reply') return <Answer text={text} close={close} />
  return <Enter start={text} close={close} />
}
function Enter({ start, close }: { start: string; close: () => void }) {
  const [text, setText] = useState(start)
  return (
    <Dialog open onClose={close} title={t('Enter a code')}>
      <Form
        submit={t('Continue')}
        cancel={close}
        onSubmit={async () => {
          // Messengers like to add words around a link.
          const c = /airlink:\/\/(?:pair|watch|add|reply)\/[\w\s-]+/.exec(text)?.[0]
          if (!c) throw Object.assign(new Error(), { code: 'code_invalid' })
          code.set(c.trim())
        }}
      >
        <Field
          label={t('Code')}
          hint={t('From another device of yours, or from somebody who shares something')}
        >
          <Textarea
            autoFocus={!isPhone}
            required
            rows={4}
            spellCheck={false}
            className="font-mono text-xs"
            placeholder="airlink://…"
            value={text}
            onChange={(e) => setText(e.target.value)}
          />
        </Field>
        {isPhone && (
          <Button
            icon={<ScanLine className="size-4" />}
            onClick={() => {
              close()
              void scan()
            }}
          >
            {t('Scan a QR code')}
          </Button>
        )}
      </Form>
    </Dialog>
  )
}
/** When no way leads to the other side, it may still find the way here. */
export function WayBack({ text }: { text: string }) {
  const [back, setBack] = useState('')
  useEffect(() => void call<string>('code_reply', { code: text }).then(setBack, () => {}), [text])
  if (!back) return null
  return (
    <div className="grid gap-3">
      <p>
        {t(
          'The other device cannot be reached directly. Send this answer back. If it is entered there, both try at the same time, which opens many networks.',
        )}
      </p>
      <Code>{back}</Code>
      {isPhone && (
        <span>
          <Send text={back} label={t('Send')} />
        </span>
      )}
      <p className="text-sm text-dim">
        {t(
          'It always works when both are in the same Wi-Fi or VPN. There is no server in between that could help out.',
        )}
      </p>
    </div>
  )
}
function Pair({ text, close }: { text: string; close: () => void }) {
  const [far, setFar] = useState(false)
  return (
    <Dialog open onClose={close} title={t('Connect with your other device?')}>
      <Form
        submit={far ? t('Try again') : t('Connect')}
        cancel={close}
        onSubmit={async () => {
          try {
            const name = await change<string>('device_join', { code: text })
            toast(t('{name} is connected', { name: name || 'Airlink' }))
            goPage('devices')
            close()
          } catch (e) {
            if (codeOf(e) !== 'peer_unreachable') throw e
            setFar(true)
          }
        }}
      >
        {far ? (
          <WayBack text={text} />
        ) : (
          <>
            <p>
              {t(
                'Both devices then have the same hosts, passwords, keys, snippets and panels, and stay in step.',
              )}
            </p>
            <Note kind="warn">
              {t('Only for your own devices. Whoever made this code gets everything that is saved here.')}
            </Note>
          </>
        )}
      </Form>
    </Dialog>
  )
}
function Answer({ text, close }: { text: string; close: () => void }) {
  return (
    <Dialog open onClose={close} title={t('Call the other device back?')}>
      <Form
        submit={t('Continue')}
        cancel={close}
        onSubmit={async () => {
          await call('code_answer', { code: text })
          toast(t('Trying for two minutes. The other side has to keep its window open.'))
          close()
        }}
      >
        <p>{t('This answer belongs to a code that you made here.')}</p>
      </Form>
    </Dialog>
  )
}

// ── Sharing a host ──────────────────────────────────────────────────────
/** The host whose code is made */
export const sharing = store<Host | null>(null)
function ShareHost({ host, close }: { host: Host; close: () => void }) {
  const [made, setMade] = useState<{ code: string; password: string } | null>(null)
  const jump = saved.use().hosts.find((h) => h.id === host.jump)
  const parts = [
    host.hasPassword && t('the password'),
    host.key && t('the private key'),
    jump && t('the login of {name}, which the way goes through', { name: hostName(jump) }),
  ].filter(Boolean) as string[]
  return (
    <Dialog open onClose={close} title={t('Share {name}', { name: hostName(host) })}>
      {made ? (
        <div className="grid gap-4">
          <p>{t('Send the code. Tell the password another way, for example by phone.')}</p>
          {fits(made.code) && <Qr text={made.code} />}
          <Field label={t('Code')}>
            <div className="max-h-28 overflow-y-auto">
              <Code>{made.code}</Code>
            </div>
          </Field>
          <Field label={t('Password')}>
            <Code>{made.password}</Code>
          </Field>
          <div className="flex flex-wrap justify-end gap-2">
            {isPhone && <Send text={made.code} label={t('Send code')} />}
            <Button variant="primary" onClick={close}>
              {t('Done')}
            </Button>
          </div>
        </div>
      ) : (
        <Form
          submit={t('Make a code')}
          cancel={close}
          onSubmit={async () => setMade(await call('pass_make', { host: host.id }))}
        >
          <p>{t('Whoever has the code and its password adds this host to their app and can log in.')}</p>
          <p className="text-dim">
            {parts.length
              ? t('In the code: address, user, {parts}.', { parts: parts.join(', ') })
              : t('In the code: address and user. There is no login saved for this host.')}
          </p>
          {parts.length > 0 && (
            <Note kind="warn">
              {t('This cannot be taken back. To lock somebody out again, change the login on the server.')}
            </Note>
          )}
        </Form>
      )}
    </Dialog>
  )
}
interface Look {
  name: string
  address: string
  port: number
  user: string
  startup: string
  hasPassword: boolean
  key: boolean
  through: number
}
function Take({ text, close }: { text: string; close: () => void }) {
  const [password, setPassword] = useState('')
  const [look, setLook] = useState<Look | null>(null)
  const line = (label: string, v: ReactNode) => (
    <>
      <dt className="text-dim">{label}</dt>
      <dd className="selectable min-w-0 break-all">{v}</dd>
    </>
  )
  return (
    <Dialog open onClose={close} title={look ? t('Add this host?') : t('A shared host')}>
      <Form
        key={look ? 1 : 0}
        submit={look ? t('Add') : t('Continue')}
        cancel={close}
        onSubmit={async () => {
          if (!look) return setLook(await call<Look>('pass_look', { code: text, password }))
          await change('pass_take', { code: text, password })
          toast(t('{name} was added', { name: look.name || look.address }))
          goPage('hosts')
          close()
        }}
      >
        {look ? (
          <>
            <dl className="panel grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 px-4 py-3">
              {look.name && line(t('Name'), look.name)}
              {line(t('Address'), `${look.address}:${look.port}`)}
              {line(t('User'), look.user)}
              {line(
                t('Login'),
                [look.hasPassword && t('Password'), look.key && t('Key')].filter(Boolean).join(', ') ||
                  t('None'),
              )}
              {look.through > 0 && line(t('Connect through'), look.through)}
              {look.startup && line(t('Run after connecting'), <code>{look.startup}</code>)}
            </dl>
            <p className="text-sm text-dim">{t('Only add hosts from people you trust.')}</p>
          </>
        ) : (
          <Field label={t('Password')} hint={t('The one that was shown together with the code')}>
            <Input
              autoFocus
              required
              autoComplete="off"
              autoCapitalize="characters"
              spellCheck={false}
              placeholder="XXXX-XXXX-XXXX"
              className="font-mono"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          </Field>
        )}
      </Form>
    </Dialog>
  )
}

// ── Sharing a terminal ──────────────────────────────────────────────────
function ShareTerm({ pane, text }: { pane: string; text: string }) {
  const close = () => showing.set(null)
  return (
    <Dialog open onClose={close} title={t('Share this terminal')}>
      <div className="grid gap-4">
        <p>
          {t(
            'Give this code to one person. When they come, you decide whether they may only look or also type. Your login stays with you.',
          )}
        </p>
        <Qr text={text} />
        <Code>{text}</Code>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span role="status">
            <Badge tone="info">{t('Waiting')}</Badge>
          </span>
          <span className="flex flex-wrap gap-2">
            <Button variant="danger" onClick={() => void stop(pane).catch(toastError)}>
              {t('Stop sharing')}
            </Button>
            {isPhone && <Send text={text} label={t('Send')} />}
            <Button icon={<ClipboardPaste className="size-4" />} onClick={() => code.set('')}>
              {t('Enter an answer')}
            </Button>
          </span>
        </div>
      </div>
    </Dialog>
  )
}
