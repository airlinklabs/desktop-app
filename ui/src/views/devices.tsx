import { Laptop, Plus, ScanLine, Smartphone } from 'lucide-react'
import { useEffect, useState } from 'react'
import { around, change, loadAround, saved } from '../lib/core.ts'
import { call, type Device } from '../lib/ipc.ts'
import { code } from '../lib/links.ts'
import { isPhone, useNarrow } from '../lib/phone.ts'
import { Qr } from '../lib/qr.tsx'
import { t } from '../panel/lib/i18n.ts'
import {
  Badge,
  Button,
  Code,
  confirm,
  Dialog,
  EmptyState,
  Field,
  Form,
  Input,
  Menu,
  Note,
  PageHeader,
  Panel,
  Toggle,
  toast,
  toastError,
} from '../panel/ui/core.tsx'
import { scan } from './codes.tsx'
import { Tile } from './tile.tsx'

const systems: Record<string, string> = {
  windows: 'Windows',
  macos: 'macOS',
  linux: 'Linux',
  android: 'Android',
}
/** The devices of the same person. They keep the same data without any server. */
export function Devices() {
  const narrow = useNarrow()
  const { devices } = saved.use()
  const a = around.use()
  const [add, setAdd] = useState(false)
  const [name, setName] = useState(false)
  useEffect(() => void loadAround().catch(() => {}), [])
  const list = devices.toSorted(
    (x, y) => Number(y.id === a?.me) - Number(x.id === a?.me) || x.added - y.added,
  )
  const remove = async (d: Device) => {
    const me = d.id === a?.me
    const ok = await confirm({
      title: me ? t('Leave your other devices?') : t('Remove {name}?', { name: d.name }),
      body: me
        ? t('Everything saved stays here, but no longer changes with the others.')
        : t(
            'It gets no changes any more. What it already has stays there. If you lost it, also change the logins on your servers.',
          ),
      action: me ? t('Leave') : t('Remove'),
      danger: true,
    })
    if (ok) await change('device_remove', { id: d.id }).catch(toastError)
  }
  return (
    <>
      <PageHeader
        icon={<Tile />}
        title={t('Devices')}
        description={t('Hosts, keys and panels stay the same on all of them, directly and encrypted.')}
        actions={
          <>
            <Button
              icon={isPhone ? <ScanLine className="size-4" /> : null}
              onClick={() => (isPhone ? void scan() : code.set(''))}
            >
              {isPhone ? t('Scan a QR code') : t('Enter a code')}
            </Button>
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setAdd(true)}>
              {t('Add device')}
            </Button>
          </>
        }
      />
      <div className="grid gap-5">
        {devices.length < 2 ? (
          <EmptyState
            title={t('Only this device so far')}
            hint={t('Show a QR code here and scan it with the Airlink app on your phone.')}
          />
        ) : (
          <ul className="panel rows">
            {list.map((d) => {
              const me = d.id === a?.me
              const on = me || a?.live.includes(d.id)
              const state = (
                <Badge tone={on ? 'ok' : 'off'}>
                  {!on
                    ? t('Not reachable')
                    : a?.relayed.includes(d.id)
                      ? t('Connected through a relay')
                      : t('Connected directly')}
                </Badge>
              )
              return (
                <li key={d.id} className="flex items-center gap-4 px-4 py-3">
                  {d.os === 'android' ? (
                    <Smartphone className="size-5 flex-none text-dim" />
                  ) : (
                    <Laptop className="size-5 flex-none text-dim" />
                  )}
                  <span className="min-w-0 flex-1">
                    <span className="block truncate font-medium">{d.name || t('Device')}</span>
                    <span className="block truncate text-sm text-dim">
                      {me ? t('This device') : (systems[d.os] ?? d.os)}
                    </span>
                    {!me && narrow && state}
                  </span>
                  {!me && !narrow && state}
                  <Menu
                    items={[
                      me && { label: t('Rename'), onClick: () => setName(true) },
                      {
                        label: me ? t('Leave') : t('Remove'),
                        danger: true,
                        onClick: () => void remove(d),
                      },
                    ]}
                  />
                </li>
              )
            })}
          </ul>
        )}
        <Panel title={t('Way between devices')}>
          <div className="grid gap-4">
            <p className="text-dim">
              {t(
                'It works in every network: other Wi-Fi, mobile data or on the way. The devices look for a direct way. Where there is none, a public relay passes on the encrypted data and cannot read it.',
              )}
            </p>
            <Toggle
              label={t('Ask the router for an open port')}
              hint={t('Makes a direct way more likely. Only your devices and guests get in.')}
              checked={a?.router ?? true}
              onChange={async (on) => {
                await call('device_router', { on }).catch(toastError)
                await loadAround()
              }}
            />
          </div>
        </Panel>
      </div>
      {add && <Invite close={() => setAdd(false)} />}
      {name && <Rename start={a?.name ?? ''} close={() => setName(false)} />}
    </>
  )
}
function Invite({ close }: { close: () => void }) {
  const [text, setText] = useState('')
  const before = useState(() => saved.get().devices.length)[0]
  const count = saved.use().devices.length
  const stop = () => {
    void call('device_uninvite')
    close()
  }
  useEffect(() => {
    call<string>('device_invite').then(setText, (e) => {
      toastError(e)
      close()
    })
    // Longer than the code lives, nobody needs to look at it.
    const timer = setTimeout(() => {
      toast(t('The code has expired.'))
      stop()
    }, 5 * 60_000)
    return () => clearTimeout(timer)
  }, [])
  // The other device is there.
  useEffect(() => {
    if (count > Math.max(1, before)) close()
  }, [count])
  return (
    <Dialog open onClose={stop} title={t('Add device')}>
      {text && (
        <div className="grid gap-4">
          <p>{t('Open Airlink on the other device, go to “Devices” and scan this code.')}</p>
          <Qr text={text} />
          <details>
            <summary className="text-sm text-dim">{t('No camera? Enter this code there:')}</summary>
            <div className="mt-2">
              <Code>{text}</Code>
            </div>
          </details>
          <Note kind="warn">
            {t(
              'The code works once, for five minutes. Show it to nobody: it gives access to everything here.',
            )}
          </Note>
        </div>
      )}
    </Dialog>
  )
}
function Rename({ start, close }: { start: string; close: () => void }) {
  const [name, setName] = useState(start)
  return (
    <Dialog open onClose={close} title={t('Name of this device')}>
      <Form
        submit={t('Save')}
        cancel={close}
        onSubmit={async () => {
          await change('device_rename', { name })
          await loadAround()
          close()
        }}
      >
        <Field label={t('Name')}>
          <Input autoFocus required maxLength={40} value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
      </Form>
    </Dialog>
  )
}
