package com.omarchy.connect.service

import android.app.Notification
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import android.util.Log
import com.omarchy.connect.protocol.PacketBody

/**
 * Skeleton NotificationListenerService that captures phone notifications and
 * prepares `PacketBody.Notification` payloads for the QUIC transport layer.
 *
 * Users must explicitly grant Notification Access in Android Settings.
 */
class NotificationListener : NotificationListenerService() {
    override fun onNotificationPosted(sbn: StatusBarNotification) {
        if (sbn.packageName == packageName) return
        val extras = sbn.notification.extras
        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString().orEmpty()
        val body = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString().orEmpty()
        if (title.isBlank() && body.isBlank()) return

        val packet = PacketBody.Notification(
            notificationId = sbn.key,
            appName = sbn.packageName,
            title = title,
            body = body,
            dismissible = !sbn.isOngoing,
        )
        // TODO: Hand `packet` off to the foreground QUIC service queue.
        Log.d(TAG, "Captured notification: ${packet.appName} - ${packet.title}")
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification) {
        Log.d(TAG, "Notification dismissed: ${sbn.key}")
    }

    companion object {
        private const val TAG = "OmarchyNotifListener"
    }
}
