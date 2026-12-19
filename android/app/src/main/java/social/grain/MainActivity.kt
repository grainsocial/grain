package social.grain

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Log
import android.view.View
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import place.hud.shell.ShellActivity
import place.hud.shell.ShellConfig

/**
 * Grain: grain.social in HUD's native shell, one web view on the build's
 * server (`BuildConfig.SERVER`), signing in in an Auth Tab that comes back
 * to its `/auth/callback`. A debug build started with `--es server <url>`
 * runs that server from then on (an empty one goes back to the build's).
 * A grain.social link opens in it as an App Link, and grain-android's
 * `grain://profile/…` as the same page on the server. Until the first page
 * can be seen, [GrainLaunch] is drawn over it.
 */
class MainActivity : ShellActivity() {
    override val config: ShellConfig by lazy {
        ShellConfig(Uri.parse(server(this)), "/auth/callback", packageName)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        if (savedInstanceState == null) useServer(intent)
        intent = link(intent)
        super.onCreate(savedInstanceState)
    }

    override fun onCreateLaunchView(): View = GrainLaunch(this)

    override fun onNewIntent(intent: Intent) {
        if (useServer(intent)) {
            // The shell runs one server for its life: a new one starts the app afresh on it.
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
            super.onNewIntent(Intent())
            return
        }
        super.onNewIntent(link(intent))
    }

    /** FCM's token, where the build has a Firebase config (a release built with `google-services.json`); none, no token. */
    override fun requestPushToken() {
        if (FirebaseApp.getApps(this).isEmpty()) {
            Log.i(TAG, "No Firebase config in this build: no push")
            return
        }
        FirebaseMessaging.getInstance().token
            .addOnSuccessListener { pushToken(it) }
            .addOnFailureListener { Log.w(TAG, "FCM gave no token: ${it.message}") }
    }

    /**
     * Keeps the server an intent names (`--es server <url>`, a debug
     * build's only), an empty one going back to the build's; whether it
     * changed what runs.
     */
    private fun useServer(intent: Intent): Boolean {
        if (!BuildConfig.DEBUG) return false
        val url = intent.getStringExtra(SERVER) ?: return false
        val was = server(this)
        val prefs = getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (url.isBlank()) prefs.edit().remove(SERVER).apply() else prefs.edit().putString(SERVER, url.trim()).apply()
        return server(this) != was
    }

    /** The intent with grain-android's `grain://profile/…` as the server's `/profile/…`, which the shell opens; any other as it is. */
    private fun link(intent: Intent): Intent {
        val uri = intent.data ?: return intent
        if (intent.action != Intent.ACTION_VIEW || uri.scheme != "grain" || uri.host != "profile") return intent
        val page = config.start.buildUpon()
            .encodedPath("/profile" + (uri.encodedPath ?: ""))
            .encodedQuery(uri.encodedQuery)
            .encodedFragment(uri.encodedFragment)
            .build()
        return Intent(intent).setData(page)
    }

    companion object {
        private const val TAG = "push"
        private const val PREFS = "grain"
        private const val SERVER = "server"

        /** The server the app runs: a debug build's kept one, else the build's. A release takes no other, and forgets one kept. */
        private fun server(context: Context): String {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            if (BuildConfig.DEBUG) return prefs.getString(SERVER, null) ?: BuildConfig.SERVER
            prefs.edit().remove(SERVER).apply()
            return BuildConfig.SERVER
        }
    }
}
