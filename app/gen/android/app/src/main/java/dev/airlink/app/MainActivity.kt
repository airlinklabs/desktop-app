package dev.airlink.app

import android.content.Context
import android.net.wifi.WifiManager
import android.os.Bundle
import android.view.View
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  /** Without it Android drops the calls with which devices find each other in the same Wi-Fi. */
  private var hears: WifiManager.MulticastLock? = null

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // The page ends where the bars of the system and the keyboard begin, so it needs to know nothing about them.
    ViewCompat.setOnApplyWindowInsetsListener(findViewById<View>(android.R.id.content)) { v, all ->
      val i = all.getInsets(
        WindowInsetsCompat.Type.systemBars() or
          WindowInsetsCompat.Type.displayCutout() or
          WindowInsetsCompat.Type.ime()
      )
      v.setPadding(i.left, i.top, i.right, i.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    // Otherwise small text is drawn larger than the page is told, and the letters of a terminal overlap.
    webView.settings.minimumFontSize = 1
    webView.settings.minimumLogicalFontSize = 1
  }

  override fun onStart() {
    super.onStart()
    val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
    hears = wifi?.createMulticastLock("airlink")?.apply {
      setReferenceCounted(false)
      acquire()
    }
  }

  override fun onStop() {
    hears?.release()
    super.onStop()
  }
}
