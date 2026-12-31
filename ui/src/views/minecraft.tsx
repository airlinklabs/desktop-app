import { Channel } from '@tauri-apps/api/core'
import { useState } from 'react'
import { call, codeOf } from '../lib/ipc.ts'
import { loadMc, type McStatus, mcStatus, mcWork, playMc } from '../lib/minecraft.ts'
import { t } from '../panel/lib/i18n.ts'
import { Badge, Button, Code, Dialog, Progress, Select, toastError } from '../panel/ui/core.tsx'
import { Row, Section } from './rows.tsx'

const sizes = [2, 3, 4, 6, 8, 12, 16]
export function MinecraftSettings() {
  const s = mcStatus.use()
  const busy = !!mcWork.use()
  const [waiting, setWaiting] = useState(false)
  const [code, setCode] = useState<{ code: string; url: string } | null>(null)
  if (!s) return null
  const signIn = async () => {
    setWaiting(true)
    try {
      const ch = new Channel<{ code: string; url: string }>()
      ch.onmessage = setCode
      await call('mc_sign_in', { code: ch })
      await loadMc()
    } catch (e) {
      if (codeOf(e) !== 'cancelled') toastError(e)
    } finally {
      setWaiting(false)
      setCode(null)
    }
  }
  const signOut = () => call('mc_sign_out').then(loadMc).catch(toastError)
  const memory = (memoryMb: number) =>
    call<McStatus>('mc_save_settings', { settings: { memoryMb } }).then(mcStatus.set, toastError)
  const now = s.settings.memoryMb
  return (
    <Section title="Minecraft">
      <Row
        label={s.account ?? t('Microsoft account')}
        hint={
          s.account
            ? t('Signed in. Right-click a Minecraft server under Hosts to join it.')
            : t('Join your Minecraft servers from here. For this you need an account that owns the game.')
        }
      >
        {s.account ? (
          <>
            <Button onClick={() => void signOut()}>{t('Sign out')}</Button>
            <Button variant="primary" disabled={busy} onClick={() => void playMc()}>
              {t('Play')}
            </Button>
          </>
        ) : (
          <Button busy={waiting} onClick={() => void signIn()}>
            {t('Sign in')}
          </Button>
        )}
      </Row>
      {code && (
        <Dialog open onClose={() => void call('mc_cancel')} title={t('Sign in with Microsoft')}>
          <div className="grid gap-4">
            <p>{t('Your browser opened. Sign in there. If it asks for a code, enter this one:')}</p>
            <p className="selectable text-center font-mono text-2xl font-semibold tracking-widest">
              {code.code}
            </p>
            <p className="text-sm text-dim">
              {t(
                'Microsoft shows the Minecraft launcher there, because Airlink uses its sign-in. Microsoft has not approved this, and Airlink is not an official Minecraft product.',
              )}
            </p>
            <p className="text-sm text-dim">{t('Nothing opened? Copy this address into your browser:')}</p>
            <Code copyText={code.url}>{code.url}</Code>
            <div className="flex items-center justify-between gap-3">
              <span role="status">
                <Badge tone="info">{t('Waiting')}</Badge>
              </span>
              <Button onClick={() => void call('mc_cancel')}>{t('Cancel')}</Button>
            </div>
          </div>
        </Dialog>
      )}
      {s.account && (
        <Row label={t('Memory for the game')}>
          <Select
            aria-label={t('Memory for the game')}
            value={String(now)}
            onChange={(e) => void memory(Number(e.target.value))}
            options={[...new Set([now, ...sizes.map((g) => g * 1024)])]
              .sort((a, b) => a - b)
              .map((m) => ({ value: String(m), label: `${+(m / 1024).toFixed(1)} GB` }))}
          />
        </Row>
      )}
    </Section>
  )
}
/** Stays at the bottom while the game is loaded and starts. */
export function MinecraftWork() {
  const w = mcWork.use()
  if (!w) return null
  const loading = w.done < w.total
  return (
    <div className="pointer-events-none fixed inset-x-4 bottom-4 z-30 flex justify-center">
      <div
        role="status"
        className="rise pointer-events-auto flex w-96 max-w-full items-center gap-4 rounded-xl border bg-panel p-3 ps-4 shadow-float"
      >
        <div className="grid min-w-0 flex-1 gap-2">
          <span className="truncate text-sm font-medium">
            {loading
              ? t('Loading Minecraft for {name}', { name: w.name })
              : t('Starting {name}', { name: w.name })}
          </span>
          {loading && <Progress value={w.done} max={w.total} label={t('Loading Minecraft')} />}
        </div>
        <Button size="sm" onClick={() => void call('mc_cancel')}>
          {t('Cancel')}
        </Button>
      </div>
    </div>
  )
}
