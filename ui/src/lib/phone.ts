import { useSyncExternalStore } from 'react'
import { call } from './ipc.ts'

/** The app is the same everywhere. These are the few places where a phone is different. */
export const isPhone = /Android/.test(navigator.userAgent)
const small = matchMedia('(max-width: 700px)')
const finger = matchMedia('(pointer: coarse)')
const use = (m: MediaQueryList) => () =>
  useSyncExternalStore(
    (f) => {
      m.addEventListener('change', f)
      return () => m.removeEventListener('change', f)
    },
    () => m.matches,
  )
/** Room for one thing at a time */
export const useNarrow = use(small)
/** Fingers need larger targets, and have no right button and no keys. */
export const useTouch = use(finger)
export const isTouch = () => finger.matches
export const phone = <T = unknown>(what: string, args: { text?: string; on?: boolean } = {}) =>
  call<T>('phone', { what, args })
