import { t } from '../panel/lib/i18n.ts'
import { toast, toastError } from '../panel/ui/core.tsx'
import { here, hostName, load, placeName } from './core.ts'
import { call, codeOf, type Host, type Panel, type Place, type Server, type Vm } from './ipc.ts'
import { type Beside, open, openOnce } from './tabs.ts'

/** The usual ways into something, the same from every page, from the search and when it is dragged somewhere. */
export const shell = (h: Host, where: Beside = false, run?: string) =>
  open({ type: 'term', target: { kind: 'host', id: h.id }, ...(run ? { run } : {}) }, hostName(h), where)
export const localShell = (where: Beside = false) =>
  open({ type: 'term', target: { kind: 'local' } }, here(), where)
/** A terminal that somebody else shares */
export const guest = (code: string) =>
  open({ type: 'term', target: { kind: 'guest', code } }, t('Shared terminal'))
export const files = (place: Place, path = '', where: Beside = false) =>
  open({ type: 'files', place, path }, placeName(place), where)
export const serverConsole = (p: string, s: Pick<Server, 'id' | 'name'>, where: Beside = false) =>
  openOnce({ type: 'console', panel: p, id: s.id }, s.name, where)
export const serial = (p: string, v: Vm) =>
  open({ type: 'term', target: { kind: 'serial', panel: p, vm: v.id } }, v.name)
export const screen = (p: string, v: Vm, where: Beside = false) =>
  openOnce({ type: 'screen', panel: p, vm: v.id }, v.name, where)

/** The saved host of a virtual machine. Offers to open a port when SSH cannot be reached from outside. */
export async function machine(panel: string, vm: string): Promise<string | null> {
  try {
    const id = await call<string>('vm_host', { panel, vm })
    await load()
    return id
  } catch (e) {
    if (codeOf(e) !== 'vm_no_ssh') toastError(e)
    else
      toast(t('This machine has no address for SSH yet.'), {
        action: {
          label: t('Open a port for SSH'),
          run: () =>
            void call('vm_open_ssh', { panel, vm }).then(
              () => toast(t('The port is open. Connect again.')),
              toastError,
            ),
        },
      })
    return null
  }
}
export async function vmShell(panel: string, v: Vm, where: Beside = false) {
  const id = await machine(panel, v.id)
  if (id) open({ type: 'term', target: { kind: 'host', id } }, v.name, where)
}
/** The way that fits the machine: its screen if it was installed with a picture, otherwise a terminal. */
export async function vmOpen(panel: string, v: Vm, where: Beside = false) {
  try {
    if (await call<boolean>('vm_graphic', { panel, vm: v.id })) return screen(panel, v, where)
  } catch (e) {
    return toastError(e)
  }
  return vmShell(panel, v, where)
}
export async function vmFiles(panel: string, v: Vm, where: Beside = false) {
  const id = await machine(panel, v.id)
  if (id) files({ kind: 'host', id }, '', where)
}
export const inPanel = (p: Panel, path: string) => call('open_url', { url: p.url + path }).catch(toastError)
