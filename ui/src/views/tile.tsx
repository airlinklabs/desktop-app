import {
  ArrowLeftRight,
  Gamepad2,
  KeyRound,
  Server,
  Settings,
  ShieldCheck,
  Smartphone,
  SquareCode,
} from 'lucide-react'
import { page } from '../lib/page.ts'
import { useLocal } from '../lib/prefs.ts'
import { themeOf } from '../lib/theme.ts'

const icons = {
  hosts: Server,
  minecraft: Gamepad2,
  forwards: ArrowLeftRight,
  keys: KeyRound,
  snippets: SquareCode,
  known: ShieldCheck,
  devices: Smartphone,
  settings: Settings,
}
/** The sign of the page in front of its title, in themes that have one */
export function Tile() {
  const Icon = icons[page.use()]
  if (themeOf(useLocal().theme) !== 'daybreak') return null
  return (
    <span aria-hidden className="tile">
      <Icon className="size-5" strokeWidth={1.6} />
    </span>
  )
}
