package dev.linewise.linewise_app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import dev.linewise.media.NativeForegroundAdmission
import dev.linewise.media.NativePlatformOwner

/** Admission/lifetime only. The Rust caller thread owns all new native work. */
class NativeMediaService : Service() {
    private var generation: Long? = null
    override fun onBind(intent: Intent?): IBinder? = null
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        try {
            if (generation == null) {
                val manager = getSystemService(NotificationManager::class.java)
                if (Build.VERSION.SDK_INT >= 26) manager.createNotificationChannel(
                    NotificationChannel(CHANNEL, "Local course processing", NotificationManager.IMPORTANCE_LOW))
                val open = PendingIntent.getActivity(this, 0,
                    checkNotNull(packageManager.getLaunchIntentForPackage(packageName)),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
                val builder = if (Build.VERSION.SDK_INT >= 26) Notification.Builder(this, CHANNEL) else Notification.Builder(this)
                val notification = builder.setSmallIcon(android.R.drawable.stat_sys_download)
                    .setContentTitle("Linewise local processing")
                    .setContentText("Local tasks are controlled from the processing queue")
                    .setContentIntent(open).setOngoing(true).build()
                if (Build.VERSION.SDK_INT >= 29) startForeground(NOTIFICATION, notification,
                    if (Build.VERSION.SDK_INT >= 35) ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROCESSING
                    else ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
                else startForeground(NOTIFICATION, notification)
                // No permission/admission is published before the system call succeeds.
                generation = NativeForegroundAdmission.admit()
            }
            deliver(true)
        } catch (_: Throwable) {
            generation?.let(NativeForegroundAdmission::revoke); generation = null
            deliver(false); stopSelf(startId)
        }
        return START_NOT_STICKY // Never restart an unknown queue operation.
    }
    override fun onTimeout(startId: Int, fgsType: Int) {
        generation?.let(NativeForegroundAdmission::revoke); generation = null
        deliver(false)
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf() // No model join on the Android main thread.
    }
    override fun onDestroy() {
        generation?.let(NativeForegroundAdmission::revoke); generation = null
        deliver(false)
        super.onDestroy()
    }
    companion object {
        private const val CHANNEL = "linewise-local-media"
        private const val NOTIFICATION = 1471
        private val main = Handler(Looper.getMainLooper())
        private val pending = mutableListOf<(Boolean) -> Unit>()
        /** Call only from a visible user interaction. System rejection is final
         * for this admission request; no background fallback or auto-resend. */
        fun startVisible(context: Context, ready: (Boolean) -> Unit) {
            check(Looper.myLooper() == Looper.getMainLooper())
            pending += ready
            val expired = Runnable { if (pending.remove(ready)) ready(false) }
            main.postDelayed(expired, 10_000)
            try {
                val intent = Intent(context.applicationContext, NativeMediaService::class.java)
                if (Build.VERSION.SDK_INT >= 26) context.applicationContext.startForegroundService(intent)
                else context.applicationContext.startService(intent)
            } catch (_: Throwable) { if (pending.remove(ready)) ready(false) }
        }
        private fun deliver(admitted: Boolean) {
            check(Looper.myLooper() == Looper.getMainLooper())
            val callbacks = pending.toList(); pending.clear()
            callbacks.forEach { runCatching { it(admitted) } }
        }
        fun stopIfIdle(context: Context): Boolean {
            if (NativePlatformOwner.gate.isBusy()) return false
            return context.applicationContext.stopService(Intent(context.applicationContext, NativeMediaService::class.java))
        }
    }
}
