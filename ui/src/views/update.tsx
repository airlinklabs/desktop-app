import { Download } from 'lucide-react'
import { call } from '../lib/ipc.ts'
import { isPhone } from '../lib/phone.ts'
import { setLocal, useLocal } from '../lib/prefs.ts'
import { tabs } from '../lib/tabs.ts'
import { asking, look, update } from '../lib/update.ts'
import { t } from '../panel/lib/i18n.ts'
import { Button, Dialog, Form, Note, Panel, Toggle, toast, useAction } from '../panel/ui/core.tsx'

export function UpdateButton() {
  const u = update.use()
  if (!u) return null
  return (
    <Button size="sm" icon={<Download className="size-4" />} onClick={() => asking.set(true)}>
      {t('Update')}
    </Button>
  )
}
export function UpdateDialog() {
  const u = update.use()
  const on = asking.use()
  const { panes } = tabs.use()
  const close = () => asking.set(false)
  if (!u || !on) return null
  const open = Object.values(panes).some((p) => p.content.type === 'term')
  return (
    <Dialog open onClose={close} title={t('Airlink {version} is there', { version: u.version })}>
      <Form
        submit={isPhone ? t('Download and install') : t('Restart and update')}
        cancel={close}
        onSubmit={async () => {
          await call('update_apply')
          close()
        }}
      >
        {u.notes && <p className="selectable max-h-60 overflow-y-auto whitespace-pre-wrap">{u.notes}</p>}
        {!isPhone && open && (
          <Note kind="warn">{t('Terminals and connections that are open now are ended.')}</Note>
        )}
      </Form>
    </Dialog>
  )
}
export function Updates({ version }: { version: string }) {
  const { updates } = useLocal()
  const u = update.use()
  const act = useAction(async () => {
    if (await look()) asking.set(true)
    else toast(t('This is the newest version.'))
  })
  return (
    <Panel title={t('Updates')} description={t('Installed: Airlink {version}', { version })}>
      <div className="grid gap-4">
        <Toggle
          label={t('Update automatically')}
          hint={
            isPhone
              ? t('The app tells you about new versions. Android asks before they are installed.')
              : t('New versions are loaded in the background and installed when you close the app.')
          }
          checked={updates}
          onChange={(on: boolean) => {
            setLocal({ updates: on })
            void call('update_auto', { on })
          }}
        />
        <div>
          {u ? (
            <Button variant="primary" onClick={() => asking.set(true)}>
              {t('Update to {version}', { version: u.version })}
            </Button>
          ) : (
            <Button busy={act.busy} onClick={() => act.run()}>
              {t('Look for updates')}
            </Button>
          )}
        </div>
      </div>
    </Panel>
  )
}
