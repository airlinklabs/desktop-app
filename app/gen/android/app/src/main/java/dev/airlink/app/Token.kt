package dev.airlink.app

import android.app.Activity
import com.yubico.yubikit.android.YubiKitManager
import com.yubico.yubikit.android.transport.nfc.NfcConfiguration
import com.yubico.yubikit.android.transport.nfc.NfcNotAvailable
import com.yubico.yubikit.android.transport.usb.UsbConfiguration
import com.yubico.yubikit.core.YubiKeyConnection
import com.yubico.yubikit.core.YubiKeyDevice
import com.yubico.yubikit.core.application.CommandState
import com.yubico.yubikit.core.fido.FidoConnection
import com.yubico.yubikit.core.fido.FidoProtocol
import com.yubico.yubikit.core.smartcard.Apdu
import com.yubico.yubikit.core.smartcard.AppId
import com.yubico.yubikit.core.smartcard.SmartCardConnection
import com.yubico.yubikit.core.smartcard.SmartCardProtocol
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * A YubiKey at the back of the phone or in its port. This only carries commands there and answers back, what they mean
 * stands in `core/src/fido/ctap.rs`.
 */
class Token(private val activity: Activity) {
  private val manager = YubiKitManager(activity)
  private val found = LinkedBlockingQueue<YubiKeyDevice>()
  private val worker = Executors.newSingleThreadExecutor()
  private var looking = false
  private var connection: YubiKeyConnection? = null
  private var carry: ((ByteArray) -> ByteArray)? = null
  @Volatile private var state = CommandState()

  /** Everything but `cancel` runs here, one after the other. */
  fun later(f: () -> Unit) {
    worker.execute(f)
  }

  private fun look() {
    if (looking) return
    looking = true
    found.clear()
    activity.runOnUiThread {
      manager.startUsbDiscovery(UsbConfiguration()) { found.offer(it) }
      try {
        // Without the check the phone would open the web page that is stored on a YubiKey.
        manager.startNfcDiscovery(NfcConfiguration().skipNdefCheck(true), activity) { found.offer(it) }
      } catch (_: NfcNotAvailable) {
        // The port still works.
      }
    }
  }

  /** Waits a second for one. Whoever wants to wait longer asks again. */
  fun open(): Boolean {
    look()
    val key = found.poll(1, TimeUnit.SECONDS) ?: return false
    state = CommandState()
    if (key.supportsConnection(FidoConnection::class.java)) {
      val c = key.openConnection(FidoConnection::class.java)
      connection = c
      val p = FidoProtocol(c)
      carry = { p.sendAndReceive(0x90.toByte(), it, state) }
    } else {
      val c = key.openConnection(SmartCardConnection::class.java)
      connection = c
      val p = SmartCardProtocol(c)
      p.select(AppId.FIDO)
      carry = { p.sendAndReceive(Apdu(0x80, 0x10, 0, 0, it)) }
    }
    return true
  }

  fun send(command: ByteArray): ByteArray = checkNotNull(carry) { "no security key" }(command)

  fun cancel() = state.cancel()

  fun close() {
    carry = null
    try {
      connection?.close()
    } catch (_: Exception) {
      // It is gone already.
    }
    connection = null
    if (!looking) return
    looking = false
    activity.runOnUiThread {
      manager.stopUsbDiscovery()
      manager.stopNfcDiscovery(activity)
    }
  }
}
