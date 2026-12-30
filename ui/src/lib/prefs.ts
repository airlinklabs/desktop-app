import { store } from '../panel/ui/core.tsx'

/** Settings of this computer. Nothing secret belongs here. */
export interface Local {
  fontSize: number
  cursor: 'block' | 'bar' | 'underline'
  blink: boolean
  copySelect: boolean
  hidden: boolean
  view: 'list' | 'grid'
  places: boolean
  /** Path of the editor for files. Empty is the first one that is installed. */
  editor: string
  /** Name of a theme in `theme.ts` */
  theme: string
  /** Load and install new versions without being asked */
  updates: boolean
  /** Closing the window leaves the app running in the tray */
  tray: boolean
  /** The person was told once that the app goes on */
  toldTray: boolean
  /** The first start is not finished, so its steps stay until the person goes on */
  setup: boolean
  /** A remark when Termius is opened */
  nudge: boolean
  /** The folder a panel's server, website or machine is filed under, by `panelId:thingKey`. Empty is none. */
  folders: Record<string, string>
}
const KEY = 'airlink.desktop'
const defaults: Local = {
  fontSize: 13,
  cursor: 'block',
  blink: true,
  copySelect: false,
  hidden: false,
  view: 'list',
  places: true,
  editor: '',
  theme: 'default',
  updates: true,
  tray: true,
  toldTray: false,
  nudge: true,
  setup: false,
  folders: {},
}
const read = (): Local => {
  try {
    return { ...defaults, ...JSON.parse(localStorage.getItem(KEY) ?? '{}') }
  } catch {
    return defaults
  }
}
const prefs = store(read())
export const useLocal = prefs.use
export const getLocal = prefs.get
export function setLocal(p: Partial<Local>) {
  prefs.set({ ...prefs.get(), ...p })
  localStorage.setItem(KEY, JSON.stringify(prefs.get()))
}
