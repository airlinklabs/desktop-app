import {
  cancel,
  checkPermissions,
  Format,
  openAppSettings,
  requestPermissions,
  scan,
} from '@tauri-apps/plugin-barcode-scanner'
import { createPortal } from 'react-dom'
import { t } from '../panel/lib/i18n.ts'
import { Button, store, toast, toastError } from '../panel/ui/core.tsx'

const scanning = store(false)
/** Reads one QR code with the camera. Nothing if the person gave up. */
export async function scanCode(): Promise<string | null> {
  try {
    let may = await checkPermissions()
    if (may !== 'granted') may = await requestPermissions()
    if (may !== 'granted') {
      toast(t('The app needs the camera to scan a code.'), {
        action: { label: t('Settings'), run: () => void openAppSettings() },
      })
      return null
    }
    scanning.set(true)
    // The camera lies behind the page, which has to make room for it.
    document.documentElement.classList.add('scanning')
    const r = await scan({ windowed: true, formats: [Format.QRCode] })
    return r.content
  } catch (e) {
    if (scanning.get()) toastError(e)
    return null
  } finally {
    scanning.set(false)
    document.documentElement.classList.remove('scanning')
  }
}
export function stopScan() {
  if (!scanning.get()) return false
  scanning.set(false)
  void cancel()
  return true
}
export function Scanner() {
  if (!scanning.use()) return null
  return createPortal(
    <div data-scanner className="fixed inset-0 z-60 flex flex-col items-center justify-end gap-6 p-6">
      <div className="my-auto aspect-square w-full max-w-72 rounded-2xl border-4 border-info" />
      <p className="rounded-md bg-panel px-4 py-2">
        {t('Point the camera at the code on the other device.')}
      </p>
      <Button onClick={stopScan}>{t('Cancel')}</Button>
    </div>,
    document.body,
  )
}
