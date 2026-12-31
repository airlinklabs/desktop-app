import './styles.css'
import { Tooltip } from '@base-ui/react/tooltip'
import { Usb } from 'lucide-react'
import { type ReactNode, StrictMode, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { begin, listen, opened, system } from './lib/core.ts'
import { receive } from './lib/drag.ts'
import { codes } from './lib/errors.ts'
import { call, codeOf, type Status } from './lib/ipc.ts'
import { carryLink } from './lib/links.ts'
import { listenShares } from './lib/share.ts'
import { applyTheme } from './lib/theme.ts'
import { applyTray, listenTray } from './lib/tray.ts'
import { watchUpdates } from './lib/update.ts'
import { addTexts } from './panel/lib/errors.ts'
import { pickLocale, setLocale, t, useLocale } from './panel/lib/i18n.ts'
import {
  Button,
  confirm,
  errorText,
  Field,
  Form,
  Logo,
  Messages,
  Note,
  PasswordInput,
  useAction,
} from './panel/ui/core.tsx'
import { Questions } from './questions.tsx'
import { Safe } from './safe.tsx'
import { Shell } from './shell.tsx'
import { NewPassword } from './views/rest.tsx'

const start = () => begin().catch((error) => system.set({ ...system.get(), status: null, error }))
function Frame({ title, hint, children }: { title: string; hint?: string; children?: ReactNode }) {
  return (
    <main className="grid h-full place-items-center overflow-y-auto bg-bg p-6">
      <div className="grid w-full max-w-sm gap-5">
        <Logo className="h-7 justify-self-start" />
        <div>
          <h1>{title}</h1>
          {hint && <p className="mt-1 text-dim">{hint}</p>}
        </div>
        {children}
      </div>
    </main>
  )
}
/** Before the vault is open there is nothing to show. */
function Gate({ status }: { status: Status | null }) {
  const { error } = system.use()
  const again = <Button onClick={start}>{t('Try again')}</Button>
  const reset = (
    <Button
      variant="danger"
      onClick={async () => {
        const ok = await confirm({
          title: t('Start with an empty vault?'),
          body: t('All saved hosts, passwords and keys of this app are deleted for good.'),
          action: t('Delete everything'),
          danger: true,
          typed: 'Airlink',
        })
        if (!ok) return
        await call('vault_reset')
        await start()
      }}
    >
      {t('Start over')}
    </Button>
  )
  if (error)
    return (
      <Frame title={t('The vault cannot be opened')}>
        <Note kind="bad">{errorText(error)}</Note>
        <div className="flex gap-2">
          {again}
          {reset}
        </div>
      </Frame>
    )
  if (status === 'new')
    return (
      <Frame
        title={t('Choose a master password')}
        hint={t(
          'Your system has no safe place for keys, so this password protects your hosts, passwords and keys. Nobody can restore it.',
        )}
      >
        <NewPassword
          submit={t('Continue')}
          run={async (password) => {
            await call('vault_create', { password })
            await opened()
          }}
        />
      </Frame>
    )
  if (status === 'locked') return <Unlock reset={reset} />
  if (status === 'closed')
    return (
      <Frame
        title={t('The key store of your system is locked')}
        hint={t('Unlock it, so the app can open your vault.')}
      >
        <div>{again}</div>
      </Frame>
    )
  if (status === 'lost')
    return (
      <Frame
        title={t('The key of the vault is gone')}
        hint={t(
          'It was kept in the key store of your system and is no longer there. If you restored a backup or changed your account, try again there.',
        )}
      >
        <div className="flex gap-2">
          {again}
          {reset}
        </div>
      </Frame>
    )
  return null
}
function Unlock({ reset }: { reset: ReactNode }) {
  const [password, setPassword] = useState('')
  const { token } = system.use()
  const key = useAction(async () => {
    try {
      await call('vault_unlock_token')
    } catch (e) {
      if (codeOf(e) === 'cancelled') return
      throw e
    }
    await opened()
  })
  return (
    <Frame title={t('Unlock the vault')}>
      {token && (
        <Button
          variant="primary"
          className="w-full"
          icon={<Usb className="size-4" />}
          busy={key.busy}
          onClick={() => key.run()}
        >
          {t('Unlock with YubiKey')}
        </Button>
      )}
      <Form
        submit={t('Unlock')}
        footer={reset}
        onSubmit={async () => {
          await call('vault_unlock', { password })
          await opened()
        }}
      >
        <Field label={t('Master password')}>
          <PasswordInput
            autoFocus={!token}
            required
            autoComplete="off"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </Field>
      </Form>
    </Frame>
  )
}
function App() {
  const locale = useLocale()
  const { status } = system.use()
  useEffect(() => {
    void start()
  }, [])
  useEffect(applyTray, [locale])
  // Terminals must survive a change of the language, so only the rest is drawn again.
  return (
    <div className="h-full" data-locale={locale}>
      {status === 'open' ? <Shell /> : <Gate status={status} />}
      <Questions />
      <Messages />
    </div>
  )
}
applyTheme()
addTexts(codes)
// Parts of the panel open links in a new window. Here the browser does that.
window.open = ((url?: string | URL) => {
  if (url) void call('open_url', { url: String(url) }).catch(() => {})
  return null
}) as typeof window.open
listen()
listenShares()
listenTray()
watchUpdates()
receive(carryLink)
await setLocale(pickLocale(localStorage.getItem('airlink.locale')))
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Tooltip.Provider delay={500}>
      <Safe>
        <App />
      </Safe>
    </Tooltip.Provider>
  </StrictMode>,
)
