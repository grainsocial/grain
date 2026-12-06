package social.grain

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import place.hud.shell.ShellActivity

/**
 * FCM's messages for this device: grain-serve's are data only, every field
 * a string, `title` and `body` beside the notification's own (`type`, and a
 * `uri` or `did`), drawn here as a notification whose tap hands those
 * fields to `MainActivity` in the shell's `EXTRA_PUSH`, for the page to
 * open the path its app file's `push.open` maps them to. A token FCM
 * rotates goes to the shell, which hands it to the page to register.
 */
class GrainMessagingService : FirebaseMessagingService() {
    override fun onNewToken(token: String) {
        ShellActivity.pushToken(token)
    }

    override fun onMessageReceived(message: RemoteMessage) {
        val data = message.data
        val title = message.notification?.title ?: data["title"] ?: return
        val body = message.notification?.body ?: data["body"].orEmpty()
        ensureChannel(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return
        val fields = Bundle().apply { for ((key, value) in data) if (key != "title" && key != "body") putString(key, value) }
        // One notification, and one tap, per subject: two about different galleries don't share a PendingIntent.
        val id = (data["uri"] ?: data["did"] ?: title).hashCode()
        val tap = PendingIntent.getActivity(
            this,
            id,
            Intent(this, MainActivity::class.java).putExtra(ShellActivity.EXTRA_PUSH, fields),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        NotificationManagerCompat.from(this).notify(id, notification(this, title, body, tap))
    }

    companion object {
        const val CHANNEL_ID = "social_activity"

        /** grain-android's notification: its glyph tinted, the text whole when expanded, gone once tapped. */
        fun notification(context: Context, title: String, body: String, tap: PendingIntent): Notification =
            NotificationCompat.Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_notification)
                .setColor(ContextCompat.getColor(context, R.color.notification_accent))
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(NotificationCompat.BigTextStyle().bigText(body))
                .setAutoCancel(true)
                .setPriority(NotificationCompat.PRIORITY_DEFAULT)
                .setContentIntent(tap)
                .build()

        /** grain-android's channel, made where it is not (the one FCM posts to as well, the manifest's default). */
        fun ensureChannel(context: Context) {
            val channel = NotificationChannel(CHANNEL_ID, context.getString(R.string.notification_channel_social), NotificationManager.IMPORTANCE_DEFAULT)
                .apply { description = context.getString(R.string.notification_channel_social_description) }
            context.getSystemService(NotificationManager::class.java)?.createNotificationChannel(channel)
        }
    }
}
