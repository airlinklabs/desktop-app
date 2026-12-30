import { errorText } from '../panel/lib/errors.ts'
import { t } from '../panel/lib/i18n.ts'
import { store, toast, toastError } from '../panel/ui/core.tsx'
import { call } from './ipc.ts'

export interface McSettings {
  enabled: boolean
  gameDir: string
  username: string
  memoryMb: number
  versionId: string
  java: string
}
export interface McProfile {
  id: string
  gameVersion: string
  loader: string
}
export interface McProgress {
  stage: string
  detail: string
  done: number
  total: number
}
export interface McVersion {
  id: string
  type: string
  released: string
}
export interface McServer {
  id: string
  shortId: string
  panel: string
  panelName: string
  name: string
  address: string
  status: string
  software: string
  version: string
  players: number
  playerNames: string[]
  image: string
  nodeOnline: boolean
}
export interface McStatus {
  settings: McSettings
  gameDir: string
  gameDirExists: boolean
  profiles: McProfile[]
  modInstalled: boolean
  modPath: string
  modVersion: string
  bridgeRunning: string | null
  bridgeFile: string
  gameRunning: boolean
  logFile: string
  progress: McProgress | null
  supportedGame: string
}

export const mcStatus = store<McStatus | null>(null)
export const mcServers = store<McServer[]>([])
export const mcVersions = store<McVersion[]>([])
export const mcError = store<string | null>(null)

export async function loadMc(): Promise<McStatus> {
  const s = await call<McStatus>('mc_status')
  mcStatus.set(s)
  return s
}

export async function loadMcServers() {
  try {
    mcServers.set(await call<McServer[]>('mc_servers'))
    mcError.set(null)
  } catch (e) {
    mcError.set(errorText(e))
  }
}

export async function loadVersions() {
  const r = await call<{ versions: McVersion[] }>('mc_versions')
  mcVersions.set(r.versions)
}

/** Starts Minecraft with the mod and sends the join request, or passes it to the game that is already open. */
export async function connectMc(panel: string, server: string, name: string) {
  try {
    const r = await call<{ launched: boolean; running: boolean }>('mc_launch', { panel, server })
    toast(
      r.launched
        ? t('Minecraft is starting. It joins {name} when the game is ready.', { name })
        : t(
            'Minecraft is already open. {name} will join when you are at the title screen or in the server list.',
            {
              name,
            },
          ),
    )
    void loadMc().catch(() => {})
  } catch (e) {
    toastError(e)
    void loadMc().catch(() => {})
  }
}
