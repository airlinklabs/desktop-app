import { listen } from '@tauri-apps/api/event'
import { t } from '../panel/lib/i18n.ts'
import { system } from './core.ts'
import { call } from './ipc.ts'
import { isPhone } from './phone.ts'
import { getLocal, setLocal } from './prefs.ts'

/** The tray gets its words from here, so this runs again after a change of the language. */
export function applyTray() {
  if (isPhone) return
  const { tray, nudge } = getLocal()
  void call('tray', { on: tray, open: t('Open Airlink'), quit: t('Quit') }).catch(() => {})
  void call('watch_termius', { on: nudge }).catch(() => {})
}
const notify = (title: string, body: string) => call('notify', { title, body })

/** Decoded here and not in a media element, because web views do not all play files of the app. */
async function sound() {
  if (system.get().os === 'linux') {
    const played = await call('sound').then(
      () => true,
      () => false,
    )
    if (played) return
  }
  const { default: data } = await import('../assets/nudge.mp3?inline')
  const bytes = Uint8Array.from(atob(data.slice(data.indexOf(',') + 1)), (c) => c.charCodeAt(0))
  const audio = new AudioContext()
  const s = audio.createBufferSource()
  s.buffer = await audio.decodeAudioData(bytes.buffer)
  s.connect(audio.destination)
  s.onended = () => void audio.close()
  await audio.resume()
  s.start()
}
let last = -1
/** What to say when Termius is opened. Never the same twice in a row. */
export async function nudge() {
  const all = [
    t('Oh, Termius. No, no, it is fine. Airlink Desktop is already open, but do take your time.'),
    t('Interesting choice. Airlink Desktop would have connected you by now. Just saying.'),
    t('We are not angry, just disappointed. Your servers are waiting in Airlink Desktop.'),
    t('Did you click the wrong icon? It happens. Airlink Desktop is the other one, the nice one.'),
  ]
  last = (last + 1 + Math.floor(Math.random() * (all.length - 1))) % all.length
  await Promise.allSettled([notify(t('Termius? Really?'), all[last]!), sound()])
}
export function listenTray() {
  if (isPhone) return
  void listen('termius', () => void nudge())
  void listen('hidden', () => {
    if (getLocal().toldTray) return
    setLocal({ toldTray: true })
    void notify(
      t('Airlink keeps running'),
      t('Connections stay open. You find the app in the tray, and there you can also quit it.'),
    ).catch(() => {})
  })
}
