import { store } from '../panel/ui/core.tsx'
import { call } from './ipc.ts'
import { getLocal } from './prefs.ts'

export interface Update {
  version: string
  notes: string | null
}
/** The newer version. On a computer it is already loaded and checked. */
export const update = store<Update | null>(null)
export const asking = store(false)

export async function look() {
  update.set(await call<Update | null>('update_find', { auto: getLocal().updates }))
  return update.get()
}
/** Soon after the start and then a few times a day. Without a network nobody needs to hear about it. */
export function watchUpdates() {
  const go = () => {
    if (getLocal().updates) void look().catch(() => {})
  }
  setTimeout(go, 10_000)
  setInterval(go, 6 * 3_600_000)
}
