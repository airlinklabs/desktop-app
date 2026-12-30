import { store } from '../panel/ui/core.tsx'
import { show } from './tabs.ts'

export type Page = 'hosts' | 'minecraft' | 'forwards' | 'keys' | 'snippets' | 'known' | 'settings' | 'devices'
export const page = store<Page>('hosts')
export const goPage = (p: Page) => {
  page.set(p)
  show(null)
}
