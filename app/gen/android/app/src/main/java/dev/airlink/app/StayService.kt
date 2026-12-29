package dev.airlink.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder

/** Runs while terminals or transfers are open. Android would cut them off as soon as another app is in front. */
class StayService : Service() {
  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val text = intent?.getStringExtra("text") ?: ""
    val open = PendingIntent.getActivity(
      this, 0, packageManager.getLaunchIntentForPackage(packageName), PendingIntent.FLAG_IMMUTABLE
    )
    getSystemService(NotificationManager::class.java).createNotificationChannel(
      NotificationChannel("open", text, NotificationManager.IMPORTANCE_LOW)
    )
    val n = Notification.Builder(this, "open")
      .setSmallIcon(R.drawable.ic_open)
      .setContentTitle(text)
      .setContentIntent(open)
      .setOngoing(true)
      .build()
    if (Build.VERSION.SDK_INT >= 34) startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
    else startForeground(1, n)
    return START_NOT_STICKY
  }

  override fun onTaskRemoved(rootIntent: Intent?) = stopSelf()
}
