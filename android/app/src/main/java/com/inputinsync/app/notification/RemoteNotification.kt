package com.inputinsync.app.notification

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.inputinsync.app.MainActivity
import com.inputinsync.app.R

/**
 * The shortcut back to a computer. It needs no service: it stays after the app
 * closes, while the connection itself is dropped to spare the battery.
 */
object RemoteNotification {
    const val EXTRA_HOST = "com.inputinsync.app.extra.HOST"
    private const val CHANNEL = "remote"
    private const val ID = 1

    fun allowed(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED

    fun show(context: Context, host: String, connected: Boolean) {
        if (!allowed(context)) return
        val manager = NotificationManagerCompat.from(context)
        manager.createNotificationChannel(
            // Quiet: it is a shortcut, not news.
            NotificationChannel(CHANNEL, context.getString(R.string.notification_channel), NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(
            context,
            0,
            Intent(context, MainActivity::class.java).putExtra(EXTRA_HOST, host),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val text = if (connected) R.string.notification_connected else R.string.notification_standby
        val notification = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_remote)
            .setContentTitle(host)
            .setContentText(context.getString(text))
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .build()
        // The permission was checked above; it can still be withdrawn meanwhile.
        try {
            manager.notify(ID, notification)
        } catch (_: SecurityException) {
        }
    }

    fun cancel(context: Context) = NotificationManagerCompat.from(context).cancel(ID)
}
