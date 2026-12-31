package dev.airlink.app

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import androidx.core.view.WindowCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

@InvokeArg
class Args {
  var text: String = ""
  var on: Boolean = false
  var port: Int = 0
}

/** Called by `app/src/phone.rs`. */
@TauriPlugin
class PhonePlugin(private val activity: Activity) : Plugin(activity) {
  // The key of the vault is encrypted with a key that never leaves the secure hardware of the phone.
  private val alias = "airlink-vault"
  private val kept get() = activity.getSharedPreferences("airlink", Context.MODE_PRIVATE)

  private fun wrapping(): SecretKey {
    val all = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (all.getKey(alias, null) as? SecretKey)?.let { return it }
    val make = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
    make.init(
      KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build()
    )
    return make.generateKey()
  }

  private fun answer(invoke: Invoke, f: () -> JSObject?) {
    try {
      invoke.resolve(f() ?: JSObject())
    } catch (e: Exception) {
      invoke.reject(e.toString())
    }
  }

  @Command
  fun keyGet(invoke: Invoke) = answer(invoke) {
    kept.getString("key", null)?.let { saved ->
      val b = Base64.decode(saved, Base64.NO_WRAP)
      val c = Cipher.getInstance("AES/GCM/NoPadding")
      c.init(Cipher.DECRYPT_MODE, wrapping(), GCMParameterSpec(128, b, 0, 12))
      JSObject().put("text", String(c.doFinal(b, 12, b.size - 12)))
    }
  }

  @Command
  fun keySet(invoke: Invoke) = answer(invoke) {
    val c = Cipher.getInstance("AES/GCM/NoPadding")
    c.init(Cipher.ENCRYPT_MODE, wrapping())
    val b = c.iv + c.doFinal(invoke.parseArgs(Args::class.java).text.toByteArray())
    check(kept.edit().putString("key", Base64.encodeToString(b, Base64.NO_WRAP)).commit())
    null
  }

  @Command
  fun keyRemove(invoke: Invoke) = answer(invoke) {
    kept.edit().remove("key").commit()
    null
  }

  @Command
  fun about(invoke: Invoke) = answer(invoke) {
    val own = Settings.Global.getString(activity.contentResolver, Settings.Global.DEVICE_NAME)
    JSObject().put("name", if (own.isNullOrBlank()) "${Build.MANUFACTURER} ${Build.MODEL}" else own)
  }

  @Command
  fun files(invoke: Invoke) = answer(invoke) {
    JSObject().put("ok", Environment.isExternalStorageManager())
  }

  @Command
  fun askFiles(invoke: Invoke) = answer(invoke) {
    val own = Uri.parse("package:${activity.packageName}")
    try {
      activity.startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, own))
    } catch (_: Exception) {
      activity.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
    }
    null
  }

  @Command
  fun busy(invoke: Invoke) = answer(invoke) {
    val a = invoke.parseArgs(Args::class.java)
    val i = Intent(activity, StayService::class.java).putExtra("text", a.text)
    if (a.on) {
      val allowed = Build.VERSION.SDK_INT < 33 ||
        activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
      // It runs without the notification too, only then nobody sees why.
      if (!allowed) activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 71)
      activity.startForegroundService(i)
    } else activity.stopService(i)
    null
  }

  @Command
  fun share(invoke: Invoke) = answer(invoke) {
    val i = Intent(Intent.ACTION_SEND).setType("text/plain")
      .putExtra(Intent.EXTRA_TEXT, invoke.parseArgs(Args::class.java).text)
    activity.startActivity(Intent.createChooser(i, null))
    null
  }

  @Command
  fun open(invoke: Invoke) = answer(invoke) {
    val f = File(invoke.parseArgs(Args::class.java).text)
    val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", f)
    val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(f.extension.lowercase()) ?: "*/*"
    val both = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
    activity.startActivity(
      Intent.createChooser(Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(both), null)
    )
    null
  }

  /** The system shows what is installed and asks. It refuses a file that is signed with another key. */
  @Command
  fun install(invoke: Invoke) = answer(invoke) {
    val f = File(invoke.parseArgs(Args::class.java).text)
    val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", f)
    activity.startActivity(
      Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    )
    null
  }

  /** Minecraft opens and joins the server. The link is the one that Microsoft describes for this. */
  @Command
  fun minecraft(invoke: Invoke) = answer(invoke) {
    val a = invoke.parseArgs(Args::class.java)
    val to = Uri.Builder().scheme("minecraft").authority("connect")
      .appendQueryParameter("serverUrl", a.text)
      .appendQueryParameter("serverPort", a.port.toString())
      .build()
    activity.startActivity(Intent(Intent.ACTION_VIEW, to).setPackage("com.mojang.minecraftpe"))
    null
  }

  /** Where the person can allow the camera again */
  @Command
  fun settings(invoke: Invoke) = answer(invoke) {
    val own = Uri.parse("package:${activity.packageName}")
    activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, own))
    null
  }

  // A YubiKey. Each of these waits, so none of them may hold up the window.
  private val token by lazy { Token(activity) }

  @Command
  fun tokenOpen(invoke: Invoke) = token.later {
    answer(invoke) { JSObject().put("ok", token.open()) }
  }

  @Command
  fun tokenSend(invoke: Invoke) = token.later {
    answer(invoke) {
      val command = Base64.decode(invoke.parseArgs(Args::class.java).text, Base64.NO_WRAP)
      JSObject().put("text", Base64.encodeToString(token.send(command), Base64.NO_WRAP))
    }
  }

  @Command
  fun tokenCancel(invoke: Invoke) = answer(invoke) {
    token.cancel()
    null
  }

  @Command
  fun tokenClose(invoke: Invoke) = token.later {
    answer(invoke) {
      token.close()
      null
    }
  }

  /** Back on the first page: out of sight, but what is open stays open. */
  @Command
  fun home(invoke: Invoke) = answer(invoke) {
    activity.moveTaskToBack(true)
    null
  }

  /** Behind the bars of the system the color of the page goes on. */
  @Command
  fun look(invoke: Invoke) = answer(invoke) {
    val a = invoke.parseArgs(Args::class.java)
    val color = Color.parseColor(a.text)
    activity.runOnUiThread {
      activity.window.decorView.setBackgroundColor(color)
      WindowCompat.getInsetsController(activity.window, activity.window.decorView).apply {
        isAppearanceLightStatusBars = !a.on
        isAppearanceLightNavigationBars = !a.on
      }
    }
    null
  }
}
