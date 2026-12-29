import { msg, t } from '../panel/lib/i18n.ts'
import type { Tone } from '../panel/ui/core.tsx'

const states: Record<string, [Tone, string]> = {
  running: ['ok', msg('Running')],
  starting: ['warn', msg('Starting')],
  stopping: ['warn', msg('Stopping')],
  installing: ['info', msg('Installing')],
  transferring: ['info', msg('Moving')],
  crashed: ['bad', msg('Crashed')],
  install_failed: ['bad', msg('Installation failed')],
  suspended: ['bad', msg('Suspended')],
  sleeping: ['off', msg('Sleeping')],
  paused: ['warn', msg('Paused')],
  offline: ['off', msg('Offline')],
  off: ['off', msg('Off')],
  creating: ['info', msg('Installing')],
  failed: ['bad', msg('Not ready')],
}
/** Name and color of the state of a server or machine. */
export const stateOf = (s: string): [Tone, string] => {
  const x = states[s]
  return x ? [x[0], t(x[1])] : ['off', t('Unknown')]
}
export const isOn = (s: string) => ['running', 'starting', 'stopping', 'paused'].includes(s)
