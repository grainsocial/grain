package social.grain

import android.Manifest
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import place.hud.kit.data.Skeleton

/**
 * Grain: web/grain.social.json's tabs along the foot, each a stack of
 * HUD's server-resolved views drawn by HUD's Android kit, its tool calls
 * made on the HUD server's /mcp, signed in or as a guest. A debug build
 * started with `--es server <url>` calls that server from then on (an empty
 * one goes back to the build's). A grain.social link (or grain://profile/…)
 * opens as its route.
 */
class MainActivity : ComponentActivity() {
    private lateinit var shell: Shell
    private lateinit var gate: UpdateGate

    /** The answer push's leave to notify waits for, while the person is asked. */
    private var answer: CompletableDeferred<Boolean>? = null
    private val notify = registerForActivityResult(ActivityResultContracts.RequestPermission()) { given ->
        answer?.complete(given)
        answer = null
    }

    /** Asks for `POST_NOTIFICATIONS` over this activity, for push (`FcmDevice`). */
    private val ask: suspend () -> Boolean = {
        val waiting = CompletableDeferred<Boolean>().also { answer = it }
        notify.launch(Manifest.permission.POST_NOTIFICATIONS)
        waiting.await()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        Grain.device(this).ask = ask
        shell = Grain.shell(this)
        gate = Grain.gate(this)
        shell.attach(this)
        if (savedInstanceState == null) handle(intent)
        // The app's event source asked while the app shows; push covers the rest.
        lifecycleScope.launch { repeatOnLifecycle(Lifecycle.State.STARTED) { shell.runEvents() } }
        setContent {
            val dark = shell.preferredDark ?: isSystemInDarkTheme()
            val view = LocalView.current
            // The bars' icons legible on the scheme drawn, which the account may choose apart from the device's.
            SideEffect {
                WindowCompat.getInsetsController(window, view).apply {
                    isAppearanceLightStatusBars = !dark && (shell.stories == null || shell.stories?.alone == true) && !shell.askingSignIn
                    isAppearanceLightNavigationBars = !dark
                }
            }
            GrainApp(shell, gate)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    override fun onResume() {
        super.onResume()
        shell.attach(this)
        shell.badges.countAll()
        lifecycleScope.launch { gate.check() }
    }

    override fun onDestroy() {
        super.onDestroy()
        shell.attach(null)
        Grain.device(this).let { if (it.ask === ask) it.ask = null }
        answer?.complete(false)
    }

    /** A server named (a debug build's only: `Shell.useServer`), a tapped notification's fields (`GrainMessagingService`), and a link to open as its route. */
    private fun handle(intent: Intent) {
        if (BuildConfig.DEBUG) intent.getStringExtra("server")?.let(shell::useServer)
        intent.getBundleExtra(GrainMessagingService.EXTRA_PUSH)?.let { fields ->
            shell.push?.tapped(fields.keySet().mapNotNull { key -> fields.getString(key)?.let { key to it } }.toMap())
        }
        val uri = intent.data ?: return
        if (intent.action != Intent.ACTION_VIEW) return
        path(uri)?.let(shell::openPath)
    }

    /** The path a link opens: a grain.social page's, or grain://profile/…'s as /profile/…. */
    private fun path(uri: Uri): String? {
        val query = uri.encodedQuery?.let { "?$it" } ?: ""
        return when {
            uri.scheme == "https" && (uri.host == shell.config.domain || uri.host == "www.${shell.config.domain}") -> (uri.encodedPath ?: "/") + query
            uri.scheme == "grain" && uri.host == "profile" -> "/profile" + (uri.encodedPath ?: "") + query
            else -> null
        }
    }
}

/** The app's one shell and update gate, for as long as its process lives, whatever activity is on show. */
object Grain {
    private var shell: Shell? = null
    private var gate: UpdateGate? = null
    private var device: FcmDevice? = null

    fun shell(context: Context): Shell = shell ?: run {
        val app = context.applicationContext
        Skeleton.use(app.getSharedPreferences("hud-skeletons", Context.MODE_PRIVATE))
        Shell(app, GrainConfig.bundled(app), device(app)).also { shell = it }
    }

    fun gate(context: Context): UpdateGate = gate ?: UpdateGate(context).also { gate = it }

    /** What push asks of the device: leave to notify, through the activity on show, and FCM's token. */
    fun device(context: Context): FcmDevice = device ?: FcmDevice(context).also { device = it }
}
