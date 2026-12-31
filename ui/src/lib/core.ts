import { t } from '../panel/lib/i18n.ts'
import { errorText, store, toast, toastError } from '../panel/ui/core.tsx'
import {
  type Around,
  call,
  type ForwardState,
  failure,
  type Host,
  type Overview,
  onCore,
  type Place,
  type Question,
  type Saved,
  type Status,
  type Transfer,
} from './ipc.ts'
import { placeKey, samePlace } from './path.ts'
import { isPhone } from './phone.ts'

/** What the core knows, kept up to date by its events. */
const nothing: Saved = {
  masterPassword: false,
  tokens: [],
  hosts: [],
  keys: [],
  snippets: [],
  forwards: [],
  known: [],
  panels: [],
  devices: [],
}
export const system = store<{
  status: Status | null
  /** Whether a YubiKey can open the locked vault */
  token: boolean
  os: string
  version: string
  error?: unknown
}>({
  status: null,
  token: false,
  os: '',
  version: '',
})
export const saved = store<Saved>(nothing)
export const questions = store<Question[]>([])
export const transfers = store<Transfer[]>([])
export const forwards = store<Record<string, ForwardState>>({})
export const overviews = store<Record<string, { data?: Overview; error?: unknown; busy: boolean }>>({})
export const around = store<Around | null>(null)
export const tray = store(false)
/** The panel opened a link. */
export const linked = new EventTarget()
/** Folders that changed. File views of them read again. */
export const touched = new EventTarget()
export const touch = (place: Place) =>
  touched.dispatchEvent(new CustomEvent('files', { detail: placeKey(place) }))

export const loadAround = async () => around.set(await call<Around>('devices'))
export async function load() {
  saved.set(await call<Saved>('saved'))
  for (const p of saved.get().panels) if (!overviews.get()[p.id]) void loadPanel(p.id)
}
export async function begin() {
  const r = await call<{ status: Status; token: boolean; os: string; version: string }>('start')
  if (r.status === 'open') await load()
  if (r.status === 'open') void loadAround().catch(() => {})
  system.set(r)
}
/** After the vault was created or opened. */
export async function opened() {
  await load()
  void loadAround().catch(() => {})
  system.set({ ...system.get(), status: 'open' })
}
export async function lock() {
  const token = saved.get().tokens.length > 0
  await call('vault_lock')
  saved.set(nothing)
  overviews.set({})
  forwards.set({})
  transfers.set([])
  system.set({ ...system.get(), status: 'locked', token })
}
/** Changes something saved and shows the new state. */
export async function change<T = void>(command: string, args: Record<string, unknown>) {
  const r = await call<T>(command, args)
  await load()
  return r
}
export async function loadPanel(id: string) {
  const put = (v: Partial<{ data: Overview; error: unknown; busy: boolean }>) =>
    overviews.set({
      ...overviews.get(),
      [id]: { ...(overviews.get()[id] ?? { busy: false }), ...v },
    })
  put({ busy: true })
  try {
    put({ data: await call<Overview>('overview', { panel: id }), error: undefined, busy: false })
  } catch (error) {
    put({ error, busy: false })
  }
}

export const here = () => (isPhone ? t('This phone') : t('This computer'))
export const hostName = (h: Host) => h.name || (h.user ? `${h.user}@${h.address}` : h.address)
/** The name of a place, as people know it. */
export function placeName(p: Place): string {
  if (p.kind === 'local') return here()
  if (p.kind === 'host') {
    const h = saved.get().hosts.find((x) => x.id === p.id)
    return h ? hostName(h) : t('Host')
  }
  return overviews.get()[p.panel]?.data?.servers.find((s) => s.id === p.id)?.name ?? t('Server')
}

const old = new Map<string, string>()
function transfer(v: Transfer) {
  const all = transfers.get()
  const i = all.findIndex((x) => x.id === v.id)
  transfers.set(i < 0 ? [...all, v] : all.with(i, v))
  const before = old.get(v.id)
  old.set(v.id, v.state)
  if (before === v.state || !['done', 'failed', 'cancelled'].includes(v.state)) return
  touch(v.to)
  if (!samePlace(v.from, v.to)) touch(v.from)
  if (v.quiet || v.state === 'cancelled') return
  if (v.state === 'failed' && v.error) toast(errorText(failure(v.error)), { bad: true })
  else if (v.problems.length)
    toast(
      t('{n, plural, one {# file was not copied} other {# files were not copied}}', { n: v.problems.length }),
      {
        bad: true,
        action: { label: t('Show'), run: () => tray.set(true) },
      },
    )
}
export function listen() {
  void onCore((e) => {
    if (e.type === 'question') questions.set([...questions.get(), e.data])
    else if (e.type === 'withdrawn') questions.set(questions.get().filter((q) => q.id !== e.data))
    else if (e.type === 'transfer') transfer(e.data)
    else if (e.type === 'forward') {
      const was = forwards.get()[e.data.id]
      forwards.set({ ...forwards.get(), [e.data.id]: e.data })
      if (e.data.error && was?.error?.code !== e.data.error.code) toastError(failure(e.data.error))
    } else if (e.type === 'edited') {
      if (e.data.error)
        toast(
          t('{name} was not saved: {reason}', {
            name: e.data.name,
            reason: errorText(failure(e.data.error)),
          }),
          {
            bad: true,
          },
        )
      else toast(t('{name} was saved', { name: e.data.name }))
    } else if (e.type === 'link') linked.dispatchEvent(new Event('link'))
    else if (e.type === 'changed') void load().catch(() => {})
    else if (e.type === 'devices') void loadAround().catch(() => {})
    else if (e.type === 'paired') toast(t('{name} is connected', { name: e.data.name }))
    else if (e.type === 'unpaired') {
      void loadAround().catch(() => {})
      toast(t('This device was removed from your other devices.'))
    }
  })
}
export function answer(q: Question, a: { values: string[]; remember: boolean } | null) {
  questions.set(questions.get().filter((x) => x.id !== q.id))
  void call('answer', { id: q.id, answer: a })
}
