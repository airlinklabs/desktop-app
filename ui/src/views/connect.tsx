import { Channel } from '@tauri-apps/api/core'
import { useState } from 'react'
import { change, loadPanel, saved } from '../lib/core.ts'
import { type AppLink, call, codeOf } from '../lib/ipc.ts'
import { connecting } from '../lib/links.ts'
import { goPage } from '../lib/page.ts'
import { t } from '../panel/lib/i18n.ts'
import { Badge, Button, Code, Dialog, Field, Form, Input, Note, toast } from '../panel/ui/core.tsx'

/** Asks for the address of a panel, or only for a yes when the panel itself sent somebody here. */
export function Connect() {
  const x = connecting.use()
  return x ? <Inner key={x.ticket?.ticket ?? x.url ?? ''} {...x} close={() => connecting.set(null)} /> : null
}
function Inner({ close, url: known, ticket }: { close: () => void; url?: string; ticket?: AppLink }) {
  const [url, setUrl] = useState(known ?? '')
  const [pin, setPin] = useState<string | null>(null)
  const [code, setCode] = useState<{ code: string; url: string } | null>(null)
  const start = async (trust: string | null) => {
    const ch = new Channel<{ code: string; url: string }>()
    ch.onmessage = setCode
    try {
      const id = ticket
        ? await change<string>('link_claim', { host: ticket.host, ticket: ticket.ticket, pin: trust })
        : await change<string>('link', { url, pin: trust, code: ch })
      void loadPanel(id)
      const p = saved.get().panels.find((x) => x.id === id)
      toast(t('{name} is connected', { name: p?.name || 'Airlink' }))
      goPage('hosts')
      close()
    } catch (e) {
      setCode(null)
      if (codeOf(e) === 'panel_certificate' && !trust) return setPin((e as any).params.fingerprint)
      if (codeOf(e) !== 'cancelled') throw e
    }
  }
  const stop = () => {
    void call('unlink')
    close()
  }
  return (
    <Dialog open onClose={stop} title={t('Connect a panel')}>
      {code ? (
        <div className="grid gap-4">
          <p>{t('Your browser opened. Sign in there and agree if it shows the same code:')}</p>
          <p className="selectable text-center font-mono text-2xl font-semibold tracking-widest">
            {code.code}
          </p>
          <p className="text-sm text-dim">{t('Nothing opened? Copy this address into your browser:')}</p>
          <Code copyText={code.url}>{code.url}</Code>
          <div className="flex items-center justify-between gap-3">
            <span role="status">
              <Badge tone="info">{t('Waiting')}</Badge>
            </span>
            <Button onClick={stop}>{t('Cancel')}</Button>
          </div>
        </div>
      ) : pin ? (
        <Form
          className="grid gap-4"
          submit={t('Trust and connect')}
          danger
          cancel={() => setPin(null)}
          onSubmit={() => start(pin)}
        >
          <Note kind="warn">
            {t(
              'Nobody vouches for the certificate of this panel. That is normal for a panel without a domain of its own. Compare the fingerprint with the one your browser shows.',
            )}
          </Note>
          <Code>{pin}</Code>
        </Form>
      ) : ticket ? (
        <Form submit={t('Connect')} cancel={close} onSubmit={() => start(null)}>
          <p>{t('Connect this app with {name}?', { name: ticket.host })}</p>
          <p className="text-sm text-dim">
            {t('Only agree if you have just clicked on “Connect the desktop app” in your panel.')}
          </p>
        </Form>
      ) : (
        <Form submit={t('Continue')} cancel={close} onSubmit={() => start(null)}>
          <Field label={t('Address of the panel')} hint={t('The same as in your browser')}>
            <Input
              autoFocus
              required
              spellCheck={false}
              placeholder="https://panel.example.com"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          </Field>
          <p className="text-sm text-dim">
            {t(
              'Even easier: open “API keys” in your account in the panel and click on “Connect the desktop app”.',
            )}
          </p>
        </Form>
      )}
    </Dialog>
  )
}
