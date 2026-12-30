import {
  Copy,
  Download,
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
  loadVersions,
  type McServer,
  type McSettings,
  type McStatus,
  type McVersion,
  mcError,
  mcServers,
  mcStatus,
  mcVersions,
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
  Progress,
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

function stageName(stage: string) {
  switch (stage) {
    case 'version':
      return t('version files')
    case 'libraries':
      return t('libraries')
    case 'assets':
      return t('game assets')
    case 'fabric':
      return t('Fabric')
    case 'java':
      return t('Java')
    default:
      return stage
  }
}

export function Minecraft() {
  const status = mcStatus.use()
  const list = mcServers.use()
  const versions = mcVersions.use()
  const error = mcError.use()
  const [draft, setDraft] = useState<McSettings | null>(null)
  const [version, setVersion] = useState('')
  const [busy, setBusy] = useState<string | null>(null)
  const [loading, setLoading] = useState(false)

  const refresh = async (quiet = false) => {
    if (!quiet) setLoading(true)
    try {
      const s = await loadMc()
      setDraft((d) => d ?? s.settings)
      if (s.settings.enabled) {
        await loadMcServers()
        try {
          await loadVersions()
          const list = mcVersions.get()
          setVersion((v) => v || list.find((x) => x.id === s.supportedGame)?.id || list[0]?.id || '')
        } catch {
          // The version list needs a network connection. The page still works with installed versions.
        }
      }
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
  // While the launcher downloads files, read the progress from the core.
  useEffect(() => {
    if (busy !== 'install') return
    const timer = setInterval(() => {
      void loadMc().catch(() => {})
    }, 800)
    return () => clearInterval(timer)
  }, [busy])
  const s = draft ?? status?.settings ?? blank
  const set = (patch: Partial<McSettings>) => setDraft({ ...s, ...patch })

  const write = async (next: McSettings, label: string) => {
    setBusy(label)
    try {
      const st = await call<McStatus>('mc_save_settings', { settings: next })
      mcStatus.set(st)
      setDraft(st.settings)
      if (st.settings.enabled) {
        await loadMcServers()
        await loadVersions().catch(() => {})
      } else {
        mcServers.set([])
      }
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
  const installMod = async () => {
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
  const install = async () => {
    if (!version) return
    setBusy('install')
    try {
      const st = await call<McStatus>('mc_install', { version })
      mcStatus.set(st)
      setDraft(st.settings)
      toast(t('Minecraft {version} is installed.', { version }))
    } catch (e) {
      toastError(e)
      const st = await loadMc().catch(() => null)
      if (st) setDraft(st.settings)
    } finally {
      setBusy(null)
    }
  }
  const play = async () => {
    setBusy('play')
    try {
      const st = await call<McStatus>('mc_save_settings', { settings: s })
      mcStatus.set(st)
      setDraft(st.settings)
      const r = await call<{ launched: boolean; running: boolean }>('mc_play')
      toast(r.launched ? t('Minecraft is starting.') : t('Minecraft is already open.'))
      await loadMc().catch(() => {})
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
        description={t('Install Minecraft and join your Airlink servers.')}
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
              'Adds the optional launcher, the Airlink mod and a local bridge. Your panel login stays in the vault and is never given to the game.',
            )}
          />
        </Panel>

        {on && (
          <>
            {status && (
              <Launcher
                s={status}
                versions={versions}
                version={version}
                setVersion={setVersion}
                busy={busy}
                install={install}
                play={play}
                pickVersion={(versionId) => void write({ ...s, versionId }, 'save')}
              />
            )}
            <Panel
              title={t('Launcher settings')}
              description={t('Memory, folder and Java for the installed game.')}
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
                <Field
                  label={t('Player name')}
                  hint={t('3 to 16 letters, numbers or underscores. Used offline.')}
                >
                  <Input
                    value={s.username}
                    spellCheck={false}
                    autoComplete="off"
                    onChange={(e) => set({ username: e.target.value })}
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
                <Field
                  label={t('Java program')}
                  hint={t('Empty uses the Java runtime that Airlink downloads for the game.')}
                >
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
                  hint={t('Empty uses the Airlink folder. It keeps the game, libraries, assets and Java.')}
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

            {status && <Setup s={status} installMod={installMod} busy={!!busy} />}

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

function Launcher({
  s,
  versions,
  version,
  setVersion,
  busy,
  install,
  play,
  pickVersion,
}: {
  s: McStatus
  versions: McVersion[]
  version: string
  setVersion: (v: string) => void
  busy: string | null
  install: () => Promise<void>
  play: () => Promise<void>
  pickVersion: (id: string) => void
}) {
  const progress = s.progress
  const total = Math.max(progress?.total ?? 0, 1)
  return (
    <Panel
      title={t('Launcher')}
      description={t('Airlink installs Minecraft, Fabric and Java itself. Pick a version and press Install.')}
    >
      <div className="grid gap-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <Field
            label={t('Minecraft version to install')}
            hint={t('The Airlink mod works with Minecraft {version}.', { version: s.supportedGame })}
          >
            <Select
              value={version}
              onChange={(e) => setVersion(e.target.value)}
              options={
                versions.length > 0
                  ? versions.map((v) => ({
                      value: v.id,
                      label: v.id === s.supportedGame ? `${v.id} · ${t('with Airlink mod')}` : v.id,
                    }))
                  : [{ value: '', label: t('Loading versions…') }]
              }
            />
          </Field>
          <Field label={t('Installed version')} hint={t('Used by Play and Connect')}>
            <Select
              value={s.settings.versionId}
              disabled={!!busy}
              onChange={(e) => pickVersion(e.target.value)}
              options={[
                { value: '', label: t('Newest installed version') },
                ...s.profiles.map((p) => ({
                  value: p.id,
                  label: p.loader ? `Fabric ${p.loader} · Minecraft ${p.gameVersion}` : p.gameVersion,
                })),
              ]}
            />
          </Field>
        </div>
        {progress && (
          <div className="grid gap-1.5">
            <Progress
              value={Math.min(progress.done, total)}
              max={total}
              label={t('Installing {what}…', { what: stageName(progress.stage) })}
            />
            {progress.total > 1 && (
              <span className="text-sm text-dim">
                {t('{done} of {total}', { done: progress.done, total: progress.total })}
              </span>
            )}
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <Button
            icon={<Download className="size-4" />}
            disabled={!!busy || !version}
            onClick={() => void install()}
          >
            {busy === 'install' ? t('Installing…') : t('Install')}
          </Button>
          <Button
            variant="primary"
            icon={<Play className="size-4" />}
            disabled={!!busy || s.profiles.length === 0}
            onClick={() => void play()}
          >
            {busy === 'play' ? t('Starting…') : t('Play')}
          </Button>
          {s.gameRunning && <Badge tone="ok">{t('Game is open')}</Badge>}
        </div>
        {s.profiles.length === 0 && !progress && (
          <Note>{t('No version is installed yet. Pick a Minecraft version and press Install.')}</Note>
        )}
        {s.profiles.length > 0 && (
          <p className="text-sm text-dim">
            {t(
              'The mod joins a server on Connect. Normal Play starts the game with the Airlink server list.',
            )}
          </p>
        )}
      </div>
    </Panel>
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

function Setup({ s, installMod, busy }: { s: McStatus; installMod: () => Promise<void>; busy: boolean }) {
  return (
    <Panel title={t('Status')} description={t('What the launcher needs on this computer.')}>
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
                : t('Not installed yet. It is copied into the mods folder when you install or play.')
            }
          />
          <Check
            ok={s.gameDirExists}
            label={t('Minecraft folder')}
            text={s.gameDir || t('Not created yet. It is created when you install a version or the mod.')}
          />
          <Check
            ok={s.profiles.length > 0}
            label={t('Installed versions')}
            text={
              s.profiles.length > 0
                ? t('{n, plural, one {# version is} other {# versions are}} ready.', {
                    n: s.profiles.length,
                  })
                : t('None yet. Install a version in the launcher panel above.')
            }
          />
        </div>
        {s.gameRunning && (
          <Note kind="ok" title={t('Minecraft is open')}>
            {t(
              'Connect sends the server to the running game. It joins when you are at the title screen or in the server list.',
            )}
          </Note>
        )}
        {!s.modInstalled && s.gameDirExists && (
          <div>
            <Button icon={<Wrench className="size-4" />} disabled={busy} onClick={() => void installMod()}>
              {t('Install the mod now')}
            </Button>
          </div>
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
