import {
  Copy,
  ExternalLink,
  Gamepad2,
  Play,
  RefreshCw,
  RotateCw,
  Save,
  SquareCode,
  Wrench,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { saved } from '../lib/core.ts'
import { useDrop } from '../lib/drag.ts'
import { call, failure } from '../lib/ipc.ts'
import {
  connectMc,
  loadMc,
  loadMcServers,
  type McServer,
  type McSettings,
  type McStatus,
  mcError,
  mcServers,
  mcStatus,
} from '../lib/minecraft.ts'
import { inPanel, serverConsole } from '../lib/open.ts'
import { stateOf } from '../lib/state.ts'
import { t } from '../panel/lib/i18n.ts'
import {
  Badge,
  Button,
  ContextMenu,
  copy,
  errorText,
  Field,
  IconButton,
  Input,
  type MenuItem,
  Note,
  PageHeader,
  Panel,
  Select,
  Toggle,
  toast,
  toastError,
} from '../panel/ui/core.tsx'
import { Power } from '../panes/console.tsx'
import { Tile } from './tile.tsx'

const blank: McSettings = {
  enabled: false,
  gameDir: '',
  username: 'Player',
  memoryMb: 2048,
  versionId: '',
  java: '',
}

export function Minecraft() {
  const status = mcStatus.use()
  const list = mcServers.use()
  const error = mcError.use()
  const [draft, setDraft] = useState<McSettings | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [loading, setLoading] = useState(false)

  const refresh = async (quiet = false) => {
    if (!quiet) setLoading(true)
    try {
      const s = await loadMc()
      setDraft((d) => d ?? s.settings)
      if (s.settings.enabled) await loadMcServers()
    } catch (e) {
      if (!quiet) toastError(e)
    } finally {
      if (!quiet) setLoading(false)
    }
  }
  useEffect(() => {
    void refresh()
  }, [])
  const on = status?.settings.enabled ?? false
  useEffect(() => {
    if (!on) return
    const timer = setInterval(() => {
      if (document.hidden) return
      void loadMc()
        .then((s) => {
          if (s.settings.enabled) return loadMcServers()
        })
        .catch(() => {})
    }, 5000)
    return () => clearInterval(timer)
  }, [on])

  const s = draft ?? status?.settings ?? blank
  const set = (patch: Partial<McSettings>) => setDraft({ ...s, ...patch })

  const write = async (next: McSettings, label: string) => {
    setBusy(label)
    try {
      const st = await call<McStatus>('mc_save_settings', { settings: next })
      mcStatus.set(st)
      setDraft(st.settings)
      if (st.settings.enabled) await loadMcServers()
      else mcServers.set([])
      toast(
        label === 'toggle'
          ? next.enabled
            ? t('Minecraft integration is on.')
            : t('Minecraft integration is off.')
          : t('Minecraft settings are saved.'),
      )
    } catch (e) {
      toastError(e)
      const st = await loadMc().catch(() => null)
      if (st) setDraft(st.settings)
    } finally {
      setBusy(null)
    }
  }
  const install = async () => {
    setBusy('mod')
    try {
      await call('mc_install_mod')
      await loadMc()
      toast(t('The Airlink mod is in the mods folder of Minecraft.'))
    } catch (e) {
      toastError(e)
    } finally {
      setBusy(null)
    }
  }

  return (
    <>
      <PageHeader
        icon={<Tile />}
        title={t('Minecraft')}
        description={t('Join your Airlink servers from here and manage them inside the game.')}
        actions={
          <IconButton
            label={t('Refresh')}
            icon={<RefreshCw className={loading ? 'size-4 animate-spin' : 'size-4'} />}
            onClick={() => void refresh()}
          />
        }
      />
      <div className="grid gap-5">
        <Panel>
          <Toggle
            checked={on}
            disabled={!!busy}
            onChange={(enabled) => void write({ ...s, enabled }, 'toggle')}
            label={t('Minecraft integration')}
            hint={t(
              'Adds an optional launcher and a local bridge. Your panel login stays in the vault and is never given to the game.',
            )}
          />
        </Panel>

        {on && (
          <>
            {status && <Setup s={status} install={install} busy={!!busy} />}
            <Panel
              title={t('Launcher settings')}
              description={t(
                'The game folder is the one that the official Minecraft launcher uses, unless you choose another.',
              )}
              actions={
                <Button
                  variant="primary"
                  icon={<Save className="size-4" />}
                  disabled={!!busy}
                  onClick={() => void write(s, 'save')}
                >
                  {t('Save')}
                </Button>
              }
            >
              <div className="grid gap-4 sm:grid-cols-2">
                <Field label={t('Player name')} hint={t('3 to 16 letters, numbers or underscores')}>
                  <Input
                    value={s.username}
                    spellCheck={false}
                    autoComplete="off"
                    onChange={(e) => set({ username: e.target.value })}
                  />
                </Field>
                <Field label={t('Fabric profile')} hint={t('Installed in the official launcher')}>
                  <Select
                    value={s.versionId}
                    onChange={(e) => set({ versionId: e.target.value })}
                    options={[
                      { value: '', label: t('Newest Fabric profile') },
                      ...(status?.profiles ?? []).map((p) => ({
                        value: p.id,
                        label: p.loader ? `Fabric ${p.loader} · Minecraft ${p.gameVersion}` : p.gameVersion,
                      })),
                    ]}
                  />
                </Field>
                <Field label={t('Memory in MB')} hint={t('Between 512 and 65536')}>
                  <Input
                    type="number"
                    min={512}
                    max={65536}
                    value={s.memoryMb}
                    onChange={(e) => set({ memoryMb: Number(e.target.value) || 2048 })}
                  />
                </Field>
                <Field label={t('Java program')} hint={t('Empty uses Java from PATH or JAVA_HOME')}>
                  <Input
                    value={s.java}
                    spellCheck={false}
                    autoComplete="off"
                    placeholder="java"
                    onChange={(e) => set({ java: e.target.value })}
                  />
                </Field>
                <Field
                  className="sm:col-span-2"
                  label={t('Minecraft folder')}
                  hint={t('Empty uses the usual folder of this system')}
                >
                  <Input
                    value={s.gameDir}
                    spellCheck={false}
                    autoComplete="off"
                    placeholder={status?.gameDir ?? ''}
                    onChange={(e) => set({ gameDir: e.target.value })}
                  />
                </Field>
              </div>
            </Panel>

            <section aria-label={t('Servers')} className="grid gap-3">
              <div className="flex items-center gap-3">
                <h2 className="min-w-0 flex-1">{t('Minecraft servers')}</h2>
                <Button
                  size="sm"
                  icon={<RefreshCw className="size-4" />}
                  onClick={() => void loadMcServers()}
                >
                  {t('Refresh')}
                </Button>
              </div>
              {error && <Note kind="bad">{error}</Note>}
              {list.length === 0 && !error && (
                <Note>
                  {t(
                    'No Minecraft servers were found. Connect an Airlink panel with a Minecraft server, then refresh.',
                  )}
                </Note>
              )}
              {list.length > 0 && (
                <div className="grid grid-cols-[repeat(auto-fill,minmax(min(360px,100%),1fr))] gap-3">
                  {list.map((x) => (
                    <ServerCard key={`${x.panel}:${x.id}`} x={x} />
                  ))}
                </div>
              )}
              <p className="text-sm text-dim">
                {t('Right-click a server for Connect with Minecraft, its desktop console and more.')}
              </p>
            </section>
          </>
        )}
      </div>
    </>
  )
}

function Check({ ok, label, text }: { ok: boolean; label: string; text: string }) {
  return (
    <div className="flex items-start gap-2.5">
      <Badge tone={ok ? 'ok' : 'warn'}>{ok ? t('Ready') : t('Needs attention')}</Badge>
      <div className="min-w-0">
        <span className="font-medium">{label}</span>
        <p className="text-sm break-all text-dim">{text}</p>
      </div>
    </div>
  )
}

function Setup({ s, install, busy }: { s: McStatus; install: () => Promise<void>; busy: boolean }) {
  const hasFabric = s.profiles.length > 0
  return (
    <Panel title={t('Setup')} description={t('What the launcher needs on this computer.')}>
      <div className="grid gap-4">
        <div className="grid gap-3.5 sm:grid-cols-2">
          <Check
            ok={!!s.bridgeRunning}
            label={t('Local bridge')}
            text={
              s.bridgeRunning
                ? t('Running at {url}', { url: s.bridgeRunning })
                : t('Not running. Turn the integration off and on again.')
            }
          />
          <Check
            ok={s.modInstalled}
            label={t('Airlink mod')}
            text={
              s.modInstalled
                ? t('Version {version} is ready in the mods folder.', { version: s.modVersion })
                : t(
                    'Not installed yet. It is copied into the mods folder when you connect or install it here.',
                  )
            }
          />
          <Check
            ok={s.gameDirExists}
            label={t('Minecraft folder')}
            text={s.gameDir || t('Not found. Set the folder in the launcher settings.')}
          />
          <Check
            ok={hasFabric}
            label={t('Fabric profile')}
            text={
              hasFabric
                ? t('{id}', { id: s.profiles[0]!.id })
                : t(
                    'No Fabric profile was found. Install Fabric for Minecraft 1.21.4 with the official launcher, then refresh.',
                  )
            }
          />
        </div>
        <Note kind={hasFabric ? 'info' : 'warn'}>
          {t(
            'The launcher starts Minecraft with an offline player name. Servers with online mode need the official launcher and a Microsoft account. Airlink servers still appear in the server list there, with the same Join and Manage screens from the mod.',
          )}
        </Note>
        {!s.modInstalled && s.gameDirExists && (
          <div>
            <Button icon={<Wrench className="size-4" />} disabled={busy} onClick={() => void install()}>
              {t('Install the mod now')}
            </Button>
          </div>
        )}
        {s.gameRunning && (
          <Note kind="ok" title={t('Minecraft is open')}>
            {t(
              'Connect sends the server to the running game. It joins when you are at the title screen or in the server list.',
            )}
          </Note>
        )}
      </div>
    </Panel>
  )
}

function ServerCard({ x }: { x: McServer }) {
  const panels = saved.use().panels
  const panel = panels.find((p) => p.id === x.panel)
  const ref = useDrop({ into: () => null, rest: () => {} })
  const state = x.nodeOnline ? x.status : 'unknown'
  const [tone, label] = stateOf(state)
  const connect = () => void connectMc(x.panel, x.id, x.name)
  const items: (MenuItem | '-')[] = [
    {
      label: t('Connect with Minecraft'),
      icon: <Gamepad2 />,
      onClick: connect,
    },
    {
      label: t('Console'),
      icon: <SquareCode />,
      onClick: () => serverConsole(x.panel, { id: x.id, name: x.name }),
    },
    {
      label: t('Copy address'),
      icon: <Copy />,
      onClick: () => void copy(x.address),
    },
    '-',
    {
      label: t('Restart'),
      icon: <RotateCw />,
      onClick: () =>
        void call('power', { panel: x.panel, id: x.id, action: 'restart' }).catch((e) =>
          toast(errorText(failure(e)), { bad: true }),
        ),
    },
    ...(panel
      ? [
          {
            label: t('Open in the browser'),
            icon: <ExternalLink />,
            onClick: () => void inPanel(panel, `/servers/${x.shortId}`),
          },
        ]
      : []),
  ]
  return (
    <ContextMenu items={items}>
      <div ref={ref} className="panel group flex items-center gap-3 p-3 transition-colors hover:border-edge">
        <span className="grid size-10 flex-none place-items-center rounded-lg bg-raise">
          <Gamepad2 className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="truncate font-medium">{x.name}</span>
            <Badge tone={tone}>{label}</Badge>
          </div>
          <span className="block truncate font-mono text-sm text-dim">{x.address}</span>
          <span className="block truncate text-sm text-dim">
            {x.software}
            {x.version ? ` ${x.version}` : ''} ·{' '}
            {t('{n, plural, one {# player} other {# players}}', { n: x.players })}
            {x.playerNames.length > 0 ? ` · ${x.playerNames.slice(0, 3).join(', ')}` : ''}
          </span>
        </div>
        <Power panel={x.panel} id={x.id} state={x.status} />
        <Button variant="primary" size="sm" icon={<Play className="size-3.5" />} onClick={connect}>
          {t('Connect')}
        </Button>
      </div>
    </ContextMenu>
  )
}
