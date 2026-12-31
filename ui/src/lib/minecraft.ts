import { t } from '../panel/lib/i18n.ts'
import { store, toast, toastError } from '../panel/ui/core.tsx'
import { call, codeOf } from './ipc.ts'
import { isPhone } from './phone.ts'

export interface McServer {
  id: string
  panel: string
  name: string
}
export interface McStatus {
  settings: { memoryMb: number }
  /** Name of the player who is signed in */
  account: string | null
  canSignIn: boolean
}
export const mcStatus = store<McStatus | null>(null)
/** Servers to join. On a computer empty as long as nobody is signed in, because then nothing can start. A phone has
 *  its own Minecraft, which joins servers for Bedrock players. */
export const mcServers = store<McServer[]>([])
/** What is being prepared, with the bytes that are there and the ones that are needed */
export const mcWork = store<{ name: string; done: number; total: number } | null>(null)

export async function loadMc() {
  if (isPhone) return mcServers.set(await call<McServer[]>('mc_servers'))
  const s = await call<McStatus>('mc_status')
  mcStatus.set(s)
  await loadMcServers()
}
export async function loadMcServers() {
  mcServers.set(mcStatus.get()?.account ? await call<McServer[]>('mc_servers') : [])
}
/** Gets the game ready and starts it, with a server to join or without. */
export async function playMc(x?: McServer) {
  if (isPhone) return void (await call('mc_launch', { server: x ? [x.panel, x.id] : null }).catch(toastError))
  if (mcWork.get()) return
  const name = x?.name ?? 'Minecraft'
  mcWork.set({ name, done: 0, total: 0 })
  const timer = setInterval(async () => {
    const p = await call<{ done: number; total: number } | null>('mc_progress').catch(() => null)
    if (p && mcWork.get()) mcWork.set({ name, ...p })
  }, 400)
  try {
    const r = await call<{ launched: boolean }>('mc_launch', { server: x ? [x.panel, x.id] : null })
    if (!r.launched) toast(t('{name} opens in the game as soon as you are at its title screen.', { name }))
  } catch (e) {
    if (codeOf(e) !== 'cancelled') toastError(e)
  } finally {
    clearInterval(timer)
    mcWork.set(null)
  }
}
