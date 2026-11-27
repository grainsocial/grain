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
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import place.hud.kit.data.Push
import kotlin.coroutines.resume

/**
 * What HUD's `Push` asks of this device: leave to notify, asked once
 * (Android 13 on) through the activity on show (`ask`, set by
 * `MainActivity`), and FCM's token, where the build has a Firebase config
 * (a release built with `google-services.json`); none, no token.
 */
class FcmDevice(context: Context) : Push.Device {
    private val app = context.applicationContext
    private val prefs = app.getSharedPreferences("grain", Context.MODE_PRIVATE)

    /** Asks the person for `POST_NOTIFICATIONS` and answers whether they gave it; null while no activity is on show. */
    var ask: (suspend () -> Boolean)? = null

    override suspend fun allowed(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        if (ContextCompat.checkSelfPermission(app, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return true
        if (prefs.getBoolean(ASKED, false)) return false
        val ask = ask ?: return false
        prefs.edit().putBoolean(ASKED, true).apply()
        return ask()
    }

    override suspend fun token(): String? {
        if (FirebaseApp.getApps(app).isEmpty()) {
            Log.i(TAG, "No Firebase config in this build: no push")
            return null
        }
        return suspendCancellableCoroutine { done ->
            FirebaseMessaging.getInstance().token
                .addOnSuccessListener { done.resume(it) }
                .addOnFailureListener {
                    Log.w(TAG, "FCM gave no token: ${it.message}")
                    done.resume(null)
                }
        }
    }

    companion object {
        private const val TAG = "push"
        private const val ASKED = "push.asked"
    }
}

/**
 * FCM's messages for this device: grain-serve's are data only, every field
 * a string, `title` and `body` beside the notification's own (`type`, and a
 * `uri` or `did`), drawn here as a notification whose tap hands those
 * fields to `MainActivity` (`EXTRA_PUSH`), which opens the path the app
 * file's `push.open` maps them to. A token FCM rotates is registered as the
 * account signed in.
 */
class GrainMessagingService : FirebaseMessagingService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onNewToken(token: String) {
        val push = Grain.shell(this).push ?: return
        scope.launch { push.registered(token) }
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
            Intent(this, MainActivity::class.java).putExtra(EXTRA_PUSH, fields),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        NotificationManagerCompat.from(this).notify(id, notification(this, title, body, tap))
    }

    companion object {
        /** The extra a tapped notification's fields come to `MainActivity` in, a Bundle of strings. */
        const val EXTRA_PUSH = "social.grain.push"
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
