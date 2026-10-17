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

/** Main-thread confined. A stop request/timeout is not an onDestroy receipt. */
internal class NativeServiceStopReceipts(
    private val busy: () -> Boolean,
    private val after: (Long, () -> Unit) -> Unit,
) {
    private class Pending(val ready: (Boolean) -> Unit)
    private var instance: Any? = null
    private var starts = 0L
    private var stopping = false
    private val pending = mutableListOf<Pending>()

    fun owner(): Any? = instance
    fun canAdmit(): Boolean = instance != null && !stopping
    fun reserveStart(): Boolean {
        if (stopping) return false
        check(starts < Long.MAX_VALUE)
        starts += 1
        return true
    }
    fun startFailed() { if (starts > 0) starts -= 1 }
    fun created(owner: Any): Boolean {
        if (instance != null && instance !== owner) return false
        instance = owner
        return true
    }
    fun startCommand(owner: Any, callerStillWaiting: Boolean = true): Boolean {
        if (instance !== owner) return false
        val requested = starts > 0
        if (requested) starts -= 1
        return requested && !stopping && callerStillWaiting
    }
    fun destroying(owner: Any) { if (instance === owner) stopping = true }
    fun destroyed(owner: Any) {
        if (instance !== owner) return // A late old instance cannot clear a new one.
        instance = null; starts = 0; stopping = false
        val callbacks = pending.toList(); pending.clear()
        callbacks.forEach { runCatching { it.ready(true) } }
    }
    fun stop(request: () -> Boolean, ready: (Boolean) -> Unit) {
        if (busy()) { ready(false); return }
        if (instance == null && starts == 0L && !stopping) { ready(true); return }
        stopping = true
        val ticket = Pending(ready); pending += ticket
        after(10_000) {
            // Retain the barrier until actual destruction, even after timeout.
            if (pending.remove(ticket)) runCatching { ticket.ready(false) }
        }
        try { request() } catch (_: Throwable) {
            if (pending.remove(ticket)) runCatching { ticket.ready(false) }
        }
    }
    /** Compatibility Boolean means request accepted, never actual stop. */
    fun legacyStop(request: () -> Boolean): Boolean {
        if (busy()) return false
        if (instance != null || starts > 0 || stopping) stopping = true
        return try { request() } catch (_: Throwable) { false }
    }
}

/** Admission/lifetime only. The Rust caller thread owns all new native work. */
class NativeMediaService : Service() {
    private var generation: Long? = null
    override fun onCreate() {
        super.onCreate()
        if (!lifetime.created(this)) stopSelf()
    }
    override fun onBind(intent: Intent?): IBinder? = null
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!lifetime.startCommand(this, generation != null || pending.isNotEmpty())) {
            if (lifetime.owner() === this) {
                lifetime.destroying(this)
                deliver(false)
            }
            stopSelf(startId)
            return START_NOT_STICKY
        }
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
            lifetime.destroying(this)
            generation?.let(NativeForegroundAdmission::revoke); generation = null
            deliver(false); stopSelf(startId)
        }
        return START_NOT_STICKY // Never restart an unknown queue operation.
    }
    override fun onTimeout(startId: Int, fgsType: Int) {
        lifetime.destroying(this)
        generation?.let(NativeForegroundAdmission::revoke); generation = null
        deliver(false)
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf() // No model join on the Android main thread.
    }
    override fun onDestroy() {
        val owned = lifetime.owner() === this
        lifetime.destroying(this)
        generation?.let(NativeForegroundAdmission::revoke); generation = null
        if (owned) deliver(false)
        super.onDestroy()
        // This is a service lifecycle receipt, not a native resources stop proof.
        lifetime.destroyed(this)
    }
    companion object {
        private const val CHANNEL = "linewise-local-media"
        private const val NOTIFICATION = 1471
        private val main = Handler(Looper.getMainLooper())
        private val lifetime = NativeServiceStopReceipts(
            { NativePlatformOwner.gate.isBusy() },
            { delay, callback -> main.postDelayed({ callback() }, delay) },
        )
        private val pending = mutableListOf<(Boolean) -> Unit>()
        /** Call only from a visible user interaction. System rejection is final
         * for this admission request; no background fallback or auto-resend. */
        fun startVisible(context: Context, ready: (Boolean) -> Unit) {
            check(Looper.myLooper() == Looper.getMainLooper())
            if (!lifetime.reserveStart()) { ready(false); return }
            pending += ready
            val expired = Runnable { if (pending.remove(ready)) ready(false) }
            main.postDelayed(expired, 10_000)
            try {
                val intent = Intent(context.applicationContext, NativeMediaService::class.java)
                if (Build.VERSION.SDK_INT >= 26) context.applicationContext.startForegroundService(intent)
                else context.applicationContext.startService(intent)
            } catch (_: Throwable) {
                lifetime.startFailed()
                if (pending.remove(ready)) ready(false)
            }
        }
        private fun deliver(admitted: Boolean) {
            check(Looper.myLooper() == Looper.getMainLooper())
            val callbacks = pending.toList(); pending.clear()
            callbacks.forEach { callback -> runCatching {
                // A prior callback can request stop reentrantly on this thread.
                callback(admitted && lifetime.canAdmit() && NativeForegroundAdmission.current() != null)
            } }
        }
        fun stopIfIdle(context: Context): Boolean {
            check(Looper.myLooper() == Looper.getMainLooper())
            return lifetime.legacyStop { requestStop(context) }
        }
        fun stopWhenIdle(context: Context, ready: (Boolean) -> Unit) {
            check(Looper.myLooper() == Looper.getMainLooper())
            lifetime.stop({ requestStop(context) }, ready)
        }
        private fun requestStop(context: Context): Boolean {
            // Do not admit a new platform call between stop request and destroy.
            (lifetime.owner() as? NativeMediaService)?.let { service ->
                service.generation?.let(NativeForegroundAdmission::revoke)
                service.generation = null
            }
            deliver(false)
            return context.applicationContext.stopService(Intent(context.applicationContext, NativeMediaService::class.java))
        }
    }
}
