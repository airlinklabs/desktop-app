import { Channel, invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { ApiError } from '../panel/lib/fail.ts'

export type Place =
  { kind: 'local' } | { kind: 'host'; id: string } | { kind: 'server'; panel: string; id: string }
export interface Entry {
  name: string
  kind: 'file' | 'dir' | 'link' | 'other'
  dir: boolean
  size: number
  modified: number
  mode: number | null
}
export interface Failure {
  code: string
  detail: string
  params?: Record<string, unknown>
}
export interface Host {
  id: string
  name: string
  group: string
  address: string
  port: number
  user: string
  hasPassword: boolean
  key: string | null
  jump: string | null
  startup: string
  favorite: boolean
  used: number
  link: { panel: string; vm: string } | null
}
export interface HostInput {
  id: string | null
  name: string
  group: string
  address: string
  port: number
  user: string
  password: string | null
  key: string | null
  jump: string | null
  startup: string
  favorite: boolean
}
export interface Key {
  id: string
  name: string
  kind: string
  public: string
  fingerprint: string
}
export interface Snippet {
  id: string
  name: string
  command: string
}
export interface Forward {
  id: string
  name: string
  kind: 'local' | 'remote' | 'dynamic'
  host: string
  bindAddress: string
  bindPort: number
  address: string
  port: number
}
export interface Panel {
  id: string
  name: string
  url: string
  user: string
}
/** Another device of the same person, or this one */
export interface Device {
  id: string
  name: string
  os: string
  added: number
}
export interface Around {
  me: string | null
  name: string
  live: string[]
  /** Those of them that no direct way leads to, so a relay passes on the encrypted data */
  relayed: string[]
  /** Whether the router may be asked for an open port */
  router: boolean
}
export interface Saved {
  masterPassword: boolean
  /** YubiKeys that open the vault too */
  tokens: { id: string; name: string }[]
  hosts: Host[]
  keys: Key[]
  snippets: Snippet[]
  forwards: Forward[]
  known: { host: string; kind: string; fingerprint: string; added: number }[]
  panels: Panel[]
  devices: Device[]
}
export interface Transfer {
  id: string
  label: string
  more: boolean
  from: Place
  to: Place
  target: string
  state: 'scanning' | 'asking' | 'running' | 'done' | 'failed' | 'cancelled'
  files: number
  filesDone: number
  bytes: number
  bytesDone: number
  speed: number
  skipped: number
  problems: { path: string; error: Failure }[]
  error: Failure | null
  results: string[]
  started: number
  quiet: boolean
}
export interface ForwardState {
  id: string
  state: 'connecting' | 'on' | 'off'
  error: Failure | null
  port: number
}
export interface Question {
  id: string
  kind:
    | 'hostNew'
    | 'hostChanged'
    | 'password'
    | 'passphrase'
    | 'interactive'
    | 'token'
    | 'tokenPin'
    | 'conflict'
    | 'guest'
  about: string
  detail: Record<string, any>
  fields: { label: string; echo: boolean }[]
  remember: boolean
}
export interface Server {
  id: string
  shortId: string
  kind: 'server' | 'site'
  site: { type: string; host: string | null; url: string | null } | null
  name: string
  status: string
  node: { name: string; online: boolean }
  image: { name: string; features?: string[] }
  address: { host: string; port: number } | null
}
export interface Vm {
  id: string
  name: string
  status: string
  state: string
  node: { name: string; online: boolean }
  addresses: string[]
  host: string | null
  image: string | null
  os: string
  suspended: boolean
}
/** A link that a panel opened, see `core/src/links.rs`. */
export interface AppLink {
  host: string
  ticket: string
  connect: boolean
  /** Instead of all of this: a code of another device */
  code?: string
  /** Instead of all of this: something that is saved here, from a shortcut on the desktop */
  open?: string
}
export interface Overview {
  servers: Server[]
  vms: Vm[]
}
export type Status = 'new' | 'locked' | 'open' | 'lost' | 'closed'
export type Target =
  | { kind: 'local' }
  | { kind: 'host'; id: string }
  | { kind: 'serial'; panel: string; vm: string }
  | { kind: 'screen'; panel: string; vm: string }
  | { kind: 'console'; panel: string; id: string }
  | { kind: 'guest'; code: string }
export type Note =
  | { t: 'live' }
  | { t: 'console'; message: any }
  | { t: 'link'; link: 'connecting' | 'direct' | 'relay' | 'offline' }
  | { t: 'asked' }
  | { t: 'size'; cols: number; rows: number }
  | { t: 'write'; on: boolean }
  | { t: 'fresh' }
  | { t: 'closed'; error: Failure | null; code: number | null }

/** The same class as in the panel, so its texts and forms work here too. */
export const failure = (e: unknown) => {
  const f = e as Partial<Failure>
  return typeof f?.code === 'string'
    ? new ApiError(0, f.code, { detail: f.detail, ...f.params })
    : new ApiError(0, 'internal', { detail: String(e) })
}
export async function call<T = void>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    return await invoke<T>(command, args)
  } catch (e) {
    throw failure(e)
  }
}
export const codeOf = (e: unknown) => (e as { code?: string })?.code

interface Events {
  question: Question
  withdrawn: string
  transfer: Transfer
  forward: ForwardState
  edited: { name: string; error: Failure | null }
  link: null
  changed: null
  devices: null
  paired: { name: string }
  unpaired: null
  guest: { share: string; name: string; state: 'joined' | 'left'; write: boolean }
  guestInput: { share: string; data: string }
}
export type CoreEvent = { [K in keyof Events]: { type: K; data: Events[K] } }[keyof Events]
export const onCore = (f: (e: CoreEvent) => void) => listen<CoreEvent>('core', (e) => f(e.payload))
export const onClosing = (f: (busy: { transfers: number; sessions: number }) => void) =>
  listen<{ transfers: number; sessions: number }>('closing', (e) => f(e.payload))

/** Output comes as raw bytes, everything else as objects. */
export function openTerminal(
  target: Target,
  size: { cols: number; rows: number },
  on: { data?: (b: Uint8Array) => void; note: (n: Note) => void },
) {
  const out = new Channel<ArrayBuffer | Note>()
  out.onmessage = (m) =>
    m instanceof ArrayBuffer ? on.data?.(new Uint8Array(m)) : on.note(m as unknown as Note)
  return call<string>('term_open', { target, ...size, out })
}

/** The screen of a VM, as raw VNC bytes. The viewer feeds them to noVNC and sends its input back. */
export function openScreen(
  panel: string,
  vm: string,
  on: { data: (b: ArrayBuffer) => void; note: (n: Note) => void },
) {
  const out = new Channel<ArrayBuffer | Note>()
  out.onmessage = (m) => (m instanceof ArrayBuffer ? on.data(m) : on.note(m as unknown as Note))
  return call<string>('term_open', { target: { kind: 'screen', panel, vm }, cols: 0, rows: 0, out })
}
export const sendScreen = (id: string, data: Uint8Array) =>
  call('screen_send', { id, data: Array.from(data) })
