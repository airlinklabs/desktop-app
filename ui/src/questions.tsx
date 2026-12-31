import { Usb } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { answer, questions } from './lib/core.ts'
import type { Question } from './lib/ipc.ts'
import { t } from './panel/lib/i18n.ts'
import { Button, Checkbox, Dialog, Field, Input, Note, PasswordInput } from './panel/ui/core.tsx'

/** Questions of the core, one after the other. */
export function Questions() {
  const q = questions.use()[0]
  return q ? <Ask key={q.id} q={q} /> : null
}
function Ask({ q }: { q: Question }) {
  const [values, setValues] = useState(q.fields.map(() => ''))
  const [remember, setRemember] = useState(false)
  const no = () => answer(q, null)
  const yes = (v = values) => answer(q, { values: v, remember })
  const d = q.detail
  if (q.kind === 'conflict') {
    const names: string[] = d.names ?? []
    return (
      <Dialog
        open
        onClose={no}
        plain
        title={
          d.edited
            ? t('{name} was changed on the server', { name: names[0] ?? '' })
            : d.count === 1
              ? t('{name} already exists', { name: names[0] ?? '' })
              : t('{n, plural, one {# file already exists} other {# files already exist}}', { n: d.count })
        }
      >
        <div className="grid gap-4">
          <p className="text-dim">
            {d.edited
              ? t('Somebody else saved it after you opened it.')
              : t('In the folder {folder}', { folder: d.folder })}
          </p>
          {d.count > 1 && (
            <ul className="panel px-4 py-2 font-mono text-sm">
              {names.map((n) => (
                <li key={n} className="truncate">
                  {n}
                </li>
              ))}
              {d.count > names.length && (
                <li className="text-dim">{t('and {n} more', { n: d.count - names.length })}</li>
              )}
            </ul>
          )}
          <div className="flex flex-wrap justify-end gap-2">
            <Button autoFocus={!!d.edited} onClick={no}>
              {t('Cancel')}
            </Button>
            {!d.edited && <Button onClick={() => yes(['skip'])}>{t('Skip')}</Button>}
            {!d.edited && (
              <Button autoFocus onClick={() => yes(['both'])}>
                {t('Keep both')}
              </Button>
            )}
            <Button variant="danger" onClick={() => yes(['replace'])}>
              {t('Replace')}
            </Button>
          </div>
        </div>
      </Dialog>
    )
  }
  if (q.kind === 'token')
    return (
      <Dialog
        open
        onClose={no}
        plain
        title={d.phone ? t('Hold your YubiKey to the phone') : t('Touch your YubiKey')}
      >
        <div className="grid gap-4">
          <div className="flex items-center gap-4">
            <Usb className="size-8 flex-none animate-pulse text-dim" />
            <div>
              {q.about && <p className="font-medium">{q.about}</p>}
              <p className="text-dim">
                {d.phone
                  ? t(
                      'Hold it to the back of the phone until this closes. NFC has to be on. Or plug it in and touch it.',
                    )
                  : t('Plug it in and touch it when it blinks.')}
              </p>
            </div>
          </div>
          <div className="flex justify-end">
            <Button autoFocus onClick={no}>
              {t('Cancel')}
            </Button>
          </div>
        </div>
      </Dialog>
    )
  if (q.kind === 'guest')
    return (
      <Dialog open onClose={no} plain title={t('Let {name} see your terminal?', { name: q.about })}>
        <div className="grid gap-4">
          <p>
            {t(
              'Whoever may type can do everything there that you can. You see all of it and can stop at any time.',
            )}
          </p>
          <p className="text-sm text-dim">{t('Device: {id}', { id: d.device })}</p>
          <div className="flex flex-wrap justify-end gap-2">
            <Button onClick={no}>{t('No')}</Button>
            <Button onClick={() => yes(['write'])}>{t('Look and type')}</Button>
            <Button autoFocus variant="primary" onClick={() => yes(['watch'])}>
              {t('Only look')}
            </Button>
          </div>
        </div>
      </Dialog>
    )
  if (q.kind === 'hostNew' || q.kind === 'hostChanged') {
    const changed = q.kind === 'hostChanged'
    const line = (label: string, v: ReactNode) => (
      <>
        <dt className="text-dim">{label}</dt>
        <dd className="selectable min-w-0 break-all font-mono text-sm">{v}</dd>
      </>
    )
    return (
      <Dialog
        open
        onClose={no}
        plain
        title={
          changed
            ? t('{name} shows another key', { name: q.about })
            : t('Do you trust {name}?', { name: q.about })
        }
      >
        <div className="grid gap-4">
          {changed ? (
            <Note kind="bad">
              {t(
                'Either the server was set up again, or somebody is between you and it and could read along. Only continue if you know why the key changed.',
              )}
            </Note>
          ) : (
            <p className="text-dim">
              {t('You connect for the first time. Compare the fingerprint if you got it from your provider.')}
            </p>
          )}
          <dl className="panel grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 px-4 py-3">
            {line(t('Address'), d.address)}
            {line(t('Kind'), d.algorithm)}
            {line(t('Fingerprint'), d.fingerprint)}
            {changed && line(t('Before'), (d.before ?? []).join('\n'))}
          </dl>
          <div className="flex flex-wrap justify-end gap-2">
            <Button autoFocus={changed} onClick={no}>
              {t('Do not connect')}
            </Button>
            <Button autoFocus={!changed} variant={changed ? 'danger' : 'primary'} onClick={() => yes([])}>
              {changed ? t('Trust the new key') : t('Trust and connect')}
            </Button>
          </div>
        </div>
      </Dialog>
    )
  }
  const pin = q.kind === 'tokenPin'
  const title = pin
    ? t('PIN of your YubiKey')
    : q.kind === 'passphrase'
      ? t('Passphrase of the key {name}', { name: q.about })
      : q.kind === 'password'
        ? t('Password for {user} on {name}', { user: d.user, name: q.about })
        : t('{name} asks', { name: q.about })
  return (
    <Dialog open onClose={no} plain title={title}>
      <form
        className="grid gap-4"
        onSubmit={(e) => {
          e.preventDefault()
          yes()
        }}
      >
        {d.again && (
          <Note kind="bad">
            {t('That was not right. Try again.')}{' '}
            {typeof d.left === 'number' &&
              t('{n, plural, one {# try is left, then it is blocked.} other {# tries are left.}}', {
                n: d.left,
              })}
          </Note>
        )}
        {pin && (
          <p className="text-dim">{t('The FIDO2 PIN that you chose for it, not your master password.')}</p>
        )}
        {/* Words of the server. Shown as they are, and marked as such. */}
        {[d.name, d.instructions].filter(Boolean).map((x: string) => (
          <p key={x} className="whitespace-pre-wrap text-dim">
            {x}
          </p>
        ))}
        {q.fields.map((f, i) => {
          const set = (v: string) => setValues(values.with(i, v))
          const label =
            f.label || (pin ? t('PIN') : q.kind === 'passphrase' ? t('Passphrase') : t('Password'))
          return (
            <Field key={i} label={label}>
              {f.echo ? (
                <Input
                  autoFocus={!i}
                  autoComplete="off"
                  value={values[i]}
                  onChange={(e) => set(e.target.value)}
                />
              ) : (
                <PasswordInput
                  autoFocus={!i}
                  autoComplete="off"
                  value={values[i]}
                  onChange={(e) => set(e.target.value)}
                />
              )}
            </Field>
          )
        })}
        {q.remember && (
          <Checkbox
            label={t('Save in the vault')}
            checked={remember}
            onChange={(e) => setRemember(e.target.checked)}
          />
        )}
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={no}>{t('Cancel')}</Button>
          <Button type="submit" variant="primary">
            {t('Continue')}
          </Button>
        </div>
      </form>
    </Dialog>
  )
}
