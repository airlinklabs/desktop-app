import { msg } from '../panel/lib/i18n.ts'
import { apply } from '../panel/lib/prefs.ts'
import { getLocal, setLocal } from './prefs.ts'

/** The themes that come with the app, see `themes.css`. Each one has a light and a dark side. */
export const themes = { default: msg('Default'), daybreak: 'Daybreak' }
export type Theme = keyof typeof themes
export const themeOf = (name: string): Theme => (Object.hasOwn(themes, name) ? (name as Theme) : 'default')
export function applyTheme() {
  document.documentElement.dataset.look = themeOf(getLocal().theme)
  apply()
}
export function setTheme(theme: Theme) {
  setLocal({ theme })
  applyTheme()
}
