import { open as pick } from '@tauri-apps/plugin-dialog'
import { Copy, KeyRound, Play, Plus, Trash2, Usb } from 'lucide-react'
import { useEffect, useState } from 'react'
import { change, forwards, hostName, lock, saved, system } from '../lib/core.ts'
import { call, codeOf, type Forward, failure, type Snippet } from '../lib/ipc.ts'
import { code, connecting } from '../lib/links.ts'
import { shell } from '../lib/open.ts'
import { base } from '../lib/path.ts'
import { isPhone, useNarrow } from '../lib/phone.ts'
import { setLocal, useLocal } from '../lib/prefs.ts'
import { tabs } from '../lib/tabs.ts'
import { setTheme, type Theme, themeOf, themes } from '../lib/theme.ts'
import { applyTray } from '../lib/tray.ts'
import { date } from '../panel/lib/format.ts'
import { getLocale, languages, setLocale, t } from '../panel/lib/i18n.ts'
import { setPrefs, usePrefs } from '../panel/lib/prefs.ts'
import {
  Badge,
  Button,
  Checkbox,
  Code,
  confirm,
  copy,
  Dialog,
  EmptyState,
  errorText,
  Field,
  Form,
  IconButton,
  Input,
  Menu,
  Note,
  PageHeader,
  PasswordInput,
  Segmented,
  Select,
  Textarea,
  Toggle,
  toast,
  toastError,
  useAction,
} from '../panel/ui/core.tsx'
import { typing } from '../panes/term.tsx'
import { scan } from './codes.tsx'
import { importSsh } from './import.ts'
import { MinecraftSettings } from './minecraft.tsx'
import { Row, Section, SwitchRow } from './rows.tsx'
import { Tile } from './tile.tsx'
import { Updates } from './update.tsx'

const drop = async (kind: string, id: string, name: string, body: string) => {
  const ok = await confirm({ title: t('Delete {name}?', { name }), body, action: t('Delete'), danger: true })
  if (ok) await change('delete', { kind, id })
}

// ── Port forwarding ─────────────────────────────────────────────────────
export function Forwards() {
  const narrow = useNarrow()
  const s = saved.use()
  const states = forwards.use()
  const [edit, setEdit] = useState<Partial<Forward> | null>(null)
  const kinds = { local: t('To here'), remote: t('To the server'), dynamic: t('Proxy') }
  return (
    <>
      <PageHeader
        icon={<Tile />}
        title={t('Port forwarding')}
        description={t('Reach services behind a server as if they ran here, or the other way round.')}
        actions={
          <Button
            variant="primary"
            disabled={!s.hosts.length}
            icon={<Plus className="size-4" />}
            onClick={() => setEdit({})}
          >
            {t('New forward')}
          </Button>
        }
      />
      {!s.forwards.length ? (
        <EmptyState
          title={t('No forwards yet')}
          hint={
            s.hosts.length
              ? t('For example a database that only listens on the server itself.')
              : t('Add a host first.')
          }
        />
      ) : (
        <ul className="panel rows">
          {s.forwards.map((f) => {
            const st = states[f.id]
            const h = s.hosts.find((x) => x.id === f.host)
            const on = st && st.state !== 'off'
            const port = (st?.state === 'on' && st.port) || f.bindPort
            const here = `${f.bindAddress || '127.0.0.1'}:${port || t('any port')}`
            const there = `${f.address}:${f.port}`
            const text =
              f.kind === 'local'
                ? `${here} → ${there}`
                : f.kind === 'remote'
                  ? `${here} (${h ? hostName(h) : ''}) → ${there}`
                  : `SOCKS5 ${here}`
            const state = st?.error ? (
              <span className="block max-w-64 truncate text-sm text-bad" title={errorText(failure(st.error))}>
                {errorText(failure(st.error))}
              </span>
            ) : (
              <Badge tone={st?.state === 'on' ? 'ok' : st?.state === 'connecting' ? 'info' : 'off'}>
                {st?.state === 'on' ? t('On') : st?.state === 'connecting' ? t('Connecting') : t('Off')}
              </Badge>
            )
            return (
              <li key={f.id} className="flex items-center gap-4 px-4 py-3">
                <Toggle
                  label={<span className="sr-only">{f.name || text}</span>}
                  checked={!!on}
                  onChange={(v: boolean) => void call('forward_set', { id: f.id, on: v })}
                />
                <button type="button" className="min-w-0 flex-1 text-start" onClick={() => setEdit(f)}>
                  <span className="block truncate font-medium">{f.name || text}</span>
                  <span className="block truncate text-sm text-dim">
                    {kinds[f.kind]} · {h ? hostName(h) : t('Host')} {f.name && `· ${text}`}
                  </span>
                  {narrow && state}
                </button>
                {!narrow && state}
                <Menu
                  items={[
                    { label: t('Edit'), onClick: () => setEdit(f) },
                    f.kind !== 'remote' && { label: t('Copy address'), onClick: () => void copy(here) },
                    '-',
                    {
                      label: t('Delete'),
                      danger: true,
                      onClick: () =>
                        void drop('forward', f.id, f.name || text, t('Open connections through it end.')),
                    },
                  ]}
                />
              </li>
            )
          })}
        </ul>
      )}
      {edit && <ForwardDialog f={edit} close={() => setEdit(null)} />}
    </>
  )
}
function ForwardDialog({ f, close }: { f: Partial<Forward>; close: () => void }) {
  const { hosts } = saved.use()
  const [v, setV] = useState<Forward>({
    id: '',
    name: '',
    kind: 'local',
    host: hosts[0]?.id ?? '',
    bindAddress: '',
    bindPort: 0,
    address: '127.0.0.1',
    port: 0,
    ...f,
  })
  const set = (p: Partial<Forward>) => setV({ ...v, ...p })
  const port = (label: string, key: 'port' | 'bindPort', min: number, hint?: string) => (
    <Field label={label} {...(hint ? { hint } : {})}>
      <Input
        type="number"
        required={min > 0}
        min={min}
        max={65535}
        value={v[key] || ''}
        onChange={(e) => set({ [key]: Number(e.target.value) })}
      />
    </Field>
  )
  const open = v.kind !== 'remote' && !!v.bindAddress && !/^(127\.|::1$|localhost$)/.test(v.bindAddress)
  return (
    <Dialog open onClose={close} title={f.id ? t('Edit forward') : t('New forward')}>
      <Form
        submit={t('Save')}
        cancel={close}
        onSubmit={async () => {
          await change('forward_save', { forward: v })
          if (!f.id) {
            const made = saved.get().forwards.at(-1)
            if (made) await call('forward_set', { id: made.id, on: true })
          }
          close()
        }}
      >
        <Segmented
          label={t('Kind')}
          value={v.kind}
          onChange={(kind) => set({ kind })}
          options={[
            { value: 'local', label: t('To here') },
            { value: 'remote', label: t('To the server') },
            { value: 'dynamic', label: t('Proxy') },
          ]}
        />
        <p className="text-sm text-dim">
          {
            {
              local: t('A port of this computer leads to a service that the server can reach.'),
              remote: t('A port of the server leads to a service that this computer can reach.'),
              dynamic: t('Programs that use this SOCKS5 proxy reach everything the way the server does.'),
            }[v.kind]
          }
        </p>
        <Field label={t('Host')}>
          <Select
            value={v.host}
            onChange={(e) => set({ host: e.target.value })}
            options={hosts.map((h) => ({ value: h.id, label: hostName(h) }))}
          />
        </Field>
        {v.kind !== 'dynamic' && (
          <div className="grid grid-cols-[1fr_110px] gap-3">
            <Field label={t('Address of the service')}>
              <Input
                required
                spellCheck={false}
                value={v.address}
                onChange={(e) => set({ address: e.target.value })}
              />
            </Field>
            {port(t('Port'), 'port', 1)}
          </div>
        )}
        <div className="grid grid-cols-[1fr_110px] gap-3">
          <Field label={v.kind === 'remote' ? t('Listen on the server at') : t('Listen here at')}>
            <Input
              placeholder="127.0.0.1"
              spellCheck={false}
              value={v.bindAddress}
              onChange={(e) => set({ bindAddress: e.target.value })}
            />
          </Field>
          {port(t('Port'), 'bindPort', 0)}
        </div>
        <p className="text-sm text-dim">{t('Without a port, a free one is chosen.')}</p>
        {open && <Note kind="warn">{t('Other devices in your network can use this address too.')}</Note>}
        <Field label={t('Name')}>
          <Input value={v.name} onChange={(e) => set({ name: e.target.value })} />
        </Field>
      </Form>
    </Dialog>
  )
}

// ── Keys ────────────────────────────────────────────────────────────────
export function Keys() {
  const narrow = useNarrow()
  const { keys } = saved.use()
  const [add, setAdd] = useState<'new' | 'token' | 'import' | null>(null)
  const [show, setShow] = useState<string | null>(null)
  const shown = keys.find((k) => k.id === show)
  return (
    <>
      <PageHeader
        icon={<Tile />}
        title={t('Keys')}
        description={t(
          'Safer than passwords. The private part only goes to your own devices, or to whom you give it.',
        )}
        actions={
          <>
            <Button onClick={() => setAdd('import')}>{t('Import')}</Button>
            <Button onClick={() => setAdd('token')}>{t('Use a YubiKey')}</Button>
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setAdd('new')}>
              {t('Create key')}
            </Button>
          </>
        }
      />
      {!keys.length ? (
        <EmptyState
          title={t('No keys yet')}
          hint={t('Create one and add its public part to your servers.')}
        />
      ) : (
        <ul className="panel rows">
          {keys.map((k) => (
            <li key={k.id} className="flex items-center gap-4 px-4 py-3">
              {k.kind.endsWith('-SK') ? (
                <Usb className="size-4 flex-none text-dim" />
              ) : (
                <KeyRound className="size-4 flex-none text-dim" />
              )}
              <button type="button" className="min-w-0 flex-1 text-start" onClick={() => setShow(k.id)}>
                <span className="block truncate font-medium">{k.name}</span>
                <span className="block truncate font-mono text-xs text-dim">
                  {k.kind} · {k.fingerprint}
                </span>
              </button>
              {narrow ? (
                <IconButton
                  size="sm"
                  label={t('Copy public key')}
                  icon={<Copy className="size-4" />}
                  onClick={() => copy(k.public)}
                />
              ) : (
                <Button size="sm" onClick={() => copy(k.public)}>
                  {t('Copy public key')}
                </Button>
              )}
              <IconButton
                size="sm"
                label={t('Delete')}
                icon={<Trash2 className="size-4" />}
                onClick={() =>
                  drop(
                    'key',
                    k.id,
                    k.name,
                    t('It cannot be restored. Make sure you have another way into your servers.'),
                  )
                }
              />
            </li>
          ))}
        </ul>
      )}
      {shown && (
        <Dialog open onClose={() => setShow(null)} title={shown.name}>
          <div className="grid gap-4">
            <p className="text-dim">
              {t(
                'Add this line to the file ~/.ssh/authorized_keys on the server, or choose it when you create a virtual machine.',
              )}
            </p>
            <Code copyText={shown.public}>{shown.public}</Code>
          </div>
        </Dialog>
      )}
      {add && <AddKey how={add} close={() => setAdd(null)} />}
    </>
  )
}
function AddKey({ how, close }: { how: 'new' | 'token' | 'import'; close: () => void }) {
  const [name, setName] = useState('')
  const [text, setText] = useState('')
  const [pass, setPass] = useState('')
  const [ask, setAsk] = useState(false)
  const [keep, setKeep] = useState(false)
  const [verify, setVerify] = useState(false)
  const file = async () => {
    const p = await pick({ multiple: false, directory: false })
    if (typeof p !== 'string') return
    try {
      setText(await call<string>('read_picked', { path: p }))
      if (!name) setName(base(p.replaceAll('\\', '/')))
    } catch (e) {
      toast(errorText(e), { bad: true })
    }
  }
  return (
    <Dialog
      open
      onClose={close}
      title={how === 'new' ? t('Create key') : how === 'token' ? t('Key on a YubiKey') : t('Import key')}
      {...(how === 'token'
        ? {
            description: t(
              'Signing in then only works with this YubiKey. It never leaves it, so nobody can copy it. The server needs OpenSSH 8.2 or newer.',
            ),
          }
        : {})}
    >
      <Form
        submit={how === 'import' ? t('Import') : t('Create')}
        cancel={close}
        onSubmit={async () => {
          if (how === 'new') await change('key_generate', { name })
          else if (how === 'token') await change('key_token', { name, verify })
          else
            try {
              await change('key_import', { name, text, passphrase: pass || null, keep })
            } catch (e) {
              if (codeOf(e) === 'key_encrypted') setAsk(true)
              throw e
            }
          close()
        }}
      >
        <Field label={t('Name')}>
          <Input autoFocus required maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        {how === 'token' && (
          <Checkbox
            label={t('Also ask for the PIN of the YubiKey each time')}
            checked={verify}
            onChange={(e) => setVerify(e.target.checked)}
          />
        )}
        {how === 'import' && (
          <>
            <Field label={t('Private key')}>
              <Textarea
                required
                rows={6}
                spellCheck={false}
                className="font-mono text-xs"
                placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
                value={text}
                onChange={(e) => setText(e.target.value)}
              />
            </Field>
            <Button className="justify-self-start" size="sm" onClick={file}>
              {t('Choose a file')}
            </Button>
            {ask && (
              <>
                <Field label={t('Passphrase')}>
                  <PasswordInput
                    autoFocus
                    autoComplete="off"
                    value={pass}
                    onChange={(e) => setPass(e.target.value)}
                  />
                </Field>
                <Checkbox
                  label={t('Save the passphrase in the vault')}
                  checked={keep}
                  onChange={(e) => setKeep(e.target.checked)}
                />
              </>
            )}
          </>
        )}
      </Form>
    </Dialog>
  )
}

// ── Snippets ────────────────────────────────────────────────────────────
/** Into the terminal in front, or into a new one. */
export function insertSnippet(s: Snippet, enter: boolean) {
  const now = tabs.get()
  const pane = now.tabs.find((x) => x.id === now.current)?.active
  const type = pane ? typing.get(pane) : undefined
  if (type) type(s.command.replaceAll('\n', '\r') + (enter ? '\r' : ''))
  return !!type
}
export function Snippets() {
  const { snippets, hosts } = saved.use()
  const [edit, setEdit] = useState<Snippet | null>(null)
  return (
    <>
      <PageHeader
        icon={<Tile />}
        title={t('Snippets')}
        description={t('Commands you need often. {key} runs them in the open terminal.', {
          key: navigator.platform.startsWith('Mac') ? '⌘K' : 'Ctrl+Shift+K',
        })}
        actions={
          <Button
            variant="primary"
            icon={<Plus className="size-4" />}
            onClick={() => setEdit({ id: '', name: '', command: '' })}
          >
            {t('New snippet')}
          </Button>
        }
      />
      {!snippets.length ? (
        <EmptyState title={t('No snippets yet')} />
      ) : (
        <ul className="panel rows">
          {snippets.map((s) => (
            <li key={s.id} className="flex items-center gap-4 px-4 py-3">
              <button type="button" className="min-w-0 flex-1 text-start" onClick={() => setEdit(s)}>
                <span className="block truncate font-medium">{s.name}</span>
                <span className="block truncate font-mono text-sm text-dim">{s.command}</span>
              </button>
              <Menu
                trigger={
                  <button
                    type="button"
                    aria-label={t('Run on')}
                    className="grid size-8 place-items-center rounded-md hover:bg-raise"
                  >
                    <Play className="size-4" />
                  </button>
                }
                items={hosts.map((h) => ({ label: hostName(h), onClick: () => shell(h, false, s.command) }))}
              />
              <Menu
                items={[
                  { label: t('Edit'), onClick: () => setEdit(s) },
                  { label: t('Copy'), onClick: () => void copy(s.command) },
                  '-',
                  { label: t('Delete'), danger: true, onClick: () => void drop('snippet', s.id, s.name, '') },
                ]}
              />
            </li>
          ))}
        </ul>
      )}
      {edit && (
        <Dialog open onClose={() => setEdit(null)} title={edit.id ? t('Edit snippet') : t('New snippet')}>
          <Form
            submit={t('Save')}
            cancel={() => setEdit(null)}
            onSubmit={async () => {
              await change('snippet_save', { snippet: edit })
              setEdit(null)
            }}
          >
            <Field label={t('Name')}>
              <Input
                autoFocus
                required
                value={edit.name}
                onChange={(e) => setEdit({ ...edit, name: e.target.value })}
              />
            </Field>
            <Field label={t('Command')}>
              <Textarea
                required
                rows={4}
                spellCheck={false}
                className="font-mono"
                value={edit.command}
                onChange={(e) => setEdit({ ...edit, command: e.target.value })}
              />
            </Field>
          </Form>
        </Dialog>
      )}
    </>
  )
}

// ── Known hosts ─────────────────────────────────────────────────────────
export function Known() {
  const { known } = saved.use()
  return (
    <>
      <PageHeader
        icon={<Tile />}
        title={t('Known hosts')}
        description={t('Fingerprints you trust. If a server suddenly shows another one, the app stops.')}
      />
      {!known.length ? (
        <EmptyState title={t('No known hosts yet')} />
      ) : (
        <ul className="panel rows">
          {known.map((k) => (
            <li key={`${k.host}${k.fingerprint}`} className="flex items-center gap-4 px-4 py-3">
              <span className="min-w-0 flex-1">
                <span className="block truncate font-medium">{k.host}</span>
                <span className="selectable block truncate font-mono text-xs text-dim">
                  {k.kind} · {k.fingerprint}
                </span>
              </span>
              <span className="text-sm text-dim max-sm:hidden">{date(k.added)}</span>
              <IconButton
                size="sm"
                label={t('Delete')}
                icon={<Trash2 className="size-4" />}
                onClick={() => drop('known', k.host, k.host, t('The app asks again on the next connection.'))}
              />
            </li>
          ))}
        </ul>
      )}
    </>
  )
}

// ── Settings ────────────────────────────────────────────────────────────
/** Files from “Open in an editor” go to this program, and those that the system has no program for. */
function EditorSelect() {
  const { editor } = useLocal()
  const [all, setAll] = useState<{ name: string; path: string }[]>([])
  useEffect(() => void call<typeof all>('editors').then(setAll, () => {}), [])
  const own = editor && !all.some((x) => x.path === editor)
  const options = [
    { value: '', label: all[0] ? t('Automatic ({name})', { name: all[0].name }) : t('Automatic') },
    ...all.map((x) => ({ value: x.path, label: x.name })),
    ...(own ? [{ value: editor, label: base(editor.replaceAll('\\', '/')) }] : []),
    { value: 'other', label: t('Another program') },
  ]
  return (
    <Select
      aria-label={t('Text editor')}
      value={editor}
      onChange={async (e) => {
        const v = e.target.value
        if (v !== 'other') return setLocal({ editor: v })
        const path = await pick({ title: t('Choose a program') })
        if (typeof path === 'string') setLocal({ editor: path })
      }}
      options={options}
    />
  )
}
function OpenSshButton() {
  const act = useAction(importSsh)
  return (
    <Button busy={act.busy} onClick={() => act.run()}>
      {t('Import')}
    </Button>
  )
}

export function Settings() {
  const p = usePrefs()
  const l = useLocal()
  const s = saved.use()
  const sys = system.use()
  const [password, setPassword] = useState<'set' | 'off' | 'token' | null>(null)
  const act = useAction(lock)
  return (
    <>
      <PageHeader icon={<Tile />} title={t('Settings')} />
      <div className="grid max-w-3xl gap-7">
        <Section title={t('Appearance')}>
          <Row label={t('Theme')}>
            <Segmented
              label={t('Theme')}
              value={themeOf(l.theme)}
              onChange={setTheme}
              options={Object.entries(themes).map(([value, name]) => ({
                value: value as Theme,
                label: t(name),
              }))}
            />
          </Row>
          <Row label={t('Mode')}>
            <Segmented
              label={t('Mode')}
              value={p.mode}
              onChange={(mode) => setPrefs({ mode })}
              options={[
                { value: 'system', label: t('System') },
                { value: 'dark', label: t('Dark') },
                { value: 'light', label: t('Light') },
              ]}
            />
          </Row>
          <Row label={t('Density')}>
            <Segmented
              label={t('Density')}
              value={p.density}
              onChange={(density) => setPrefs({ density })}
              options={[
                { value: 'comfortable', label: t('Comfortable') },
                { value: 'compact', label: t('Compact') },
              ]}
            />
          </Row>
          <Row label={t('Language')}>
            <Select
              aria-label={t('Language')}
              value={getLocale()}
              onChange={(e) => {
                localStorage.setItem('airlink.locale', e.target.value)
                void setLocale(e.target.value)
              }}
              options={Object.entries(languages).map(([value, label]) => ({ value, label }))}
            />
          </Row>
        </Section>
        {!isPhone && (
          <Section title={t('Background')}>
            <SwitchRow
              label={t('Keep running when closed')}
              hint={t('Connections stay open, and the app waits in the tray.')}
              checked={l.tray}
              onChange={(tray) => {
                setLocal({ tray })
                applyTray()
              }}
            />
            <SwitchRow
              label={t('Comment on Termius')}
              hint={t('A message with sound when you open Termius on this computer.')}
              checked={l.nudge}
              onChange={(nudge) => {
                setLocal({ nudge })
                applyTray()
              }}
            />
          </Section>
        )}
        <Section title={t('Terminal')}>
          <Row label={t('Text size')}>
            <Input
              type="number"
              aria-label={t('Text size')}
              min={8}
              max={28}
              value={l.fontSize}
              onChange={(e) => {
                const n = Number(e.target.value)
                if (n >= 8 && n <= 28) setLocal({ fontSize: n })
              }}
            />
          </Row>
          <Row label={t('Cursor')}>
            <Segmented
              label={t('Cursor')}
              value={l.cursor}
              onChange={(cursor) => setLocal({ cursor })}
              options={[
                { value: 'block', label: t('Filled') },
                { value: 'bar', label: t('Bar') },
                { value: 'underline', label: t('Underline') },
              ]}
            />
          </Row>
          <SwitchRow label={t('Cursor blinks')} checked={l.blink} onChange={(blink) => setLocal({ blink })} />
          {!isPhone && (
            <SwitchRow
              label={t('Copy when selecting')}
              checked={l.copySelect}
              onChange={(copySelect) => setLocal({ copySelect })}
            />
          )}
        </Section>
        <Section title={t('Hosts and files')}>
          <Row
            label={t('Airlink panel')}
            hint={t('Shows all servers, websites and virtual machines of your account here.')}
          >
            <Button onClick={() => connecting.set({})}>{t('Connect a panel')}</Button>
          </Row>
          <Row label={t('Code')} hint={t('For a host or terminal that somebody shares with you.')}>
            {isPhone && <Button onClick={() => void scan()}>{t('Scan a QR code')}</Button>}
            <Button onClick={() => code.set('')}>{t('Enter a code')}</Button>
          </Row>
          {!isPhone && (
            <Row label={t('Hosts from OpenSSH')} hint={t('Reads your ~/.ssh/config.')}>
              <OpenSshButton />
            </Row>
          )}
          {!isPhone && (
            <Row
              label={t('Text editor')}
              hint={t(
                'For “Open in an editor”. Files from the panel open in the default program for their type.',
              )}
            >
              <EditorSelect />
            </Row>
          )}
        </Section>
        {!isPhone && <MinecraftSettings />}
        <Section title={t('Security')}>
          <Row
            label={t('Master password')}
            hint={
              s.masterPassword
                ? t('Hosts, passwords and keys are encrypted with your master password.')
                : t('Hosts, passwords and keys are encrypted. The key is kept by your system.')
            }
          >
            {s.masterPassword && <Button onClick={() => setPassword('off')}>{t('Remove')}</Button>}
            <Button onClick={() => setPassword('set')}>{s.masterPassword ? t('Change') : t('Set')}</Button>
          </Row>
          <Row
            label={t('YubiKey')}
            hint={
              s.masterPassword
                ? t(
                    'Opens the vault with your YubiKey and its PIN. The master password still works if you lose it.',
                  )
                : t(
                    'Opens the vault with your YubiKey and its PIN. Set a master password first, in case you lose it.',
                  )
            }
          >
            <Button disabled={!s.masterPassword} onClick={() => setPassword('token')}>
              {t('Add a YubiKey')}
            </Button>
          </Row>
          {s.tokens.map((k) => (
            <Row key={k.id} label={k.name} hint={t('Opens the vault')}>
              <Button
                onClick={async () => {
                  const ok = await confirm({
                    title: t('Remove {name}?', { name: k.name }),
                    body: t('It does not open the vault any more. The master password still does.'),
                    action: t('Remove'),
                    danger: true,
                  })
                  if (ok) await change('vault_token_remove', { id: k.id }).catch(toastError)
                }}
              >
                {t('Remove')}
              </Button>
            </Row>
          ))}
          {s.masterPassword && (
            <Row
              label={t('Vault')}
              hint={
                s.tokens.length
                  ? t('Asks for the YubiKey or the master password again.')
                  : t('Asks for the master password again.')
              }
            >
              <Button busy={act.busy} onClick={() => act.run()}>
                {t('Lock now')}
              </Button>
            </Row>
          )}
        </Section>
        <Updates version={sys.version} />
      </div>
      {password === 'set' && (
        <Dialog
          open
          onClose={() => setPassword(null)}
          title={t('Master password')}
          description={t('You are asked for it when the app starts. Nobody can restore it.')}
        >
          <NewPassword
            submit={t('Save')}
            cancel={() => setPassword(null)}
            run={async (password) => {
              await change('vault_password', { password })
              setPassword(null)
              toast(t('Saved'))
            }}
          />
        </Dialog>
      )}
      {password === 'token' && <AddToken close={() => setPassword(null)} />}
      {password === 'off' && (
        <Dialog
          open
          onClose={() => setPassword(null)}
          title={t('Remove master password')}
          description={
            s.tokens.length
              ? t(
                  'Whoever uses your account on this computer can then open the vault. Your YubiKeys are removed too.',
                )
              : t('Whoever uses your account on this computer can then open the vault.')
          }
        >
          <Form
            submit={t('Remove')}
            cancel={() => setPassword(null)}
            onSubmit={async () => {
              await change('vault_password', { password: null })
              setPassword(null)
            }}
          >
            {null}
          </Form>
        </Dialog>
      )}
    </>
  )
}
function AddToken({ close }: { close: () => void }) {
  const [name, setName] = useState('YubiKey')
  return (
    <Dialog
      open
      onClose={close}
      title={t('Add a YubiKey')}
      description={t('The app asks for its PIN and then for two touches. It works on this device only.')}
    >
      <Form
        submit={t('Continue')}
        cancel={close}
        onSubmit={async () => {
          await change('vault_token_add', { name })
          close()
          toast(t('Your YubiKey now opens the vault'))
        }}
      >
        <Field label={t('Name')}>
          <Input autoFocus required maxLength={60} value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
      </Form>
    </Dialog>
  )
}
export function NewPassword({
  run,
  submit,
  cancel,
}: {
  run: (p: string) => Promise<void>
  submit: string
  cancel?: () => void
}) {
  const [a, setA] = useState('')
  const [b, setB] = useState('')
  return (
    <Form submit={submit} {...(cancel ? { cancel } : {})} disabled={!a || a !== b} onSubmit={() => run(a)}>
      <Field label={t('New password')} hint={t('At least 8 characters')}>
        <PasswordInput
          autoFocus
          required
          minLength={8}
          autoComplete="new-password"
          value={a}
          onChange={(e) => setA(e.target.value)}
        />
      </Field>
      <Field label={t('Repeat password')}>
        <PasswordInput
          required
          autoComplete="new-password"
          value={b}
          onChange={(e) => setB(e.target.value)}
        />
      </Field>
      {!!b && a !== b && <p className="text-sm text-bad">{t('The passwords are not the same.')}</p>}
    </Form>
  )
}
