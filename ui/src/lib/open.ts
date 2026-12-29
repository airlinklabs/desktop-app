import { t } from '../panel/lib/i18n.ts'
import { toast, toastError } from '../panel/ui/core.tsx'
import { hostName, load, placeName } from './core.ts'
import { call, codeOf, type Host, type Panel, type Place, type Server, type Vm } from './ipc.ts'
import { open, openOnce } from './tabs.ts'

/** The usual ways into something, the same from every page and from the search. */
export const shell = (h: Host, run?: string) =>
  open({ type: 'term', target: { kind: 'host', id: h.id }, ...(run ? { run } : {}) }, hostName(h))
export const localShell = () => open({ type: 'term', target: { kind: 'local' } }, t('This computer'))
export const files = (place: Place, path = '', beside = false) =>
  open({ type: 'files', place, path }, placeName(place), beside)
export const serverConsole = (p: string, s: Server) =>
  openOnce({ type: 'console', panel: p, id: s.id }, s.name)
export const serial = (p: string, v: Vm) =>
  open({ type: 'term', target: { kind: 'serial', panel: p, vm: v.id } }, v.name)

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
export async function vmShell(panel: string, v: Vm) {
  const id = await machine(panel, v.id)
  if (id) open({ type: 'term', target: { kind: 'host', id } }, v.name)
}
export async function vmFiles(panel: string, v: Vm) {
  const id = await machine(panel, v.id)
  if (id) files({ kind: 'host', id })
}
export const inPanel = (p: Panel, path: string) => call('open_url', { url: p.url + path }).catch(toastError)
