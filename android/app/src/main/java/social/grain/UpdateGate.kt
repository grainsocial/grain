package social.grain

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Request
import place.hud.kit.data.Http
import place.hud.kit.data.HudJson
import place.hud.kit.data.get
import place.hud.kit.data.number
import place.hud.kit.data.str
import place.hud.kit.support.HudColors
import place.hud.kit.support.HudType
import place.hud.kit.support.Space

/**
 * The oldest build grain.social still serves (`/app-version.json`'s
 * `android.minimumVersionCode`, AGENTS.md's "Minimum app versions"), read
 * at launch and each time the app comes to the front. Below it, the app
 * shows only "Update Grain". The last minimum read is remembered, so a
 * blocked build stays blocked offline.
 */
class UpdateGate(context: Context, private val versionCode: Int = BuildConfig.VERSION_CODE) {
    private val prefs = context.applicationContext.getSharedPreferences("grain", Context.MODE_PRIVATE)

    /** Where to update from, while this build is below the minimum; null while it is not. */
    var blocked: String? by mutableStateOf(gate(prefs.getInt(MINIMUM, 0), prefs.getString(STORE, null)))
        private set

    /** Read the minimum afresh; unreachable, what was read last stands. */
    suspend fun check() {
        val answer = withContext(Dispatchers.IO) {
            runCatching {
                Http.client.newCall(Request.Builder().url(URL).build()).execute().use { response ->
                    if (!response.isSuccessful) null else HudJson.parseToJsonElement(response.body.string())
                }
            }.getOrNull()
        } ?: return
        val android = answer["android"]
        val minimum = android["minimumVersionCode"].number?.toInt() ?: return
        val store = android.str("storeUrl") ?: DEFAULT_STORE
        prefs.edit().putInt(MINIMUM, minimum).putString(STORE, store).apply()
        blocked = gate(minimum, store)
    }

    private fun gate(minimum: Int, store: String?): String? = if (versionCode < minimum) store ?: DEFAULT_STORE else null

    companion object {
        const val URL = "https://grain.social/app-version.json"
        const val DEFAULT_STORE = "https://play.google.com/store/apps/details?id=social.grain"
        private const val MINIMUM = "update.minimumVersionCode"
        private const val STORE = "update.storeUrl"
    }
}

/** "Update Grain", which can't be dismissed: the wordmark, why, and the store's listing. */
@Composable
fun UpdateScreen(gate: UpdateGate) {
    val context = LocalContext.current
    Column(
        Modifier.fillMaxSize().background(HudColors.tileSurface).padding(Space.s5),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text("grain", style = TextStyle(fontFamily = GrainConfig.display, fontSize = 44.sp), color = HudColors.text)
        Spacer(Modifier.height(Space.s5))
        Text("Update Grain", style = HudType.title, color = HudColors.text)
        Spacer(Modifier.height(Space.s2))
        Text(
            "This version of Grain is no longer supported. Update to keep using it.",
            style = HudType.body, color = HudColors.muted, textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(Space.s5))
        Button(
            onClick = { gate.blocked?.let { context.openStore(it) } },
            colors = ButtonDefaults.buttonColors(containerColor = HudColors.primary, contentColor = HudColors.onPrimary),
            modifier = Modifier.height(48.dp),
        ) { Text("Update") }
    }
}

/** The listing in the Play app where there is one (`market://`), else wherever handles the URL. */
private fun Context.openStore(store: String) {
    val uri = Uri.parse(store)
    val market = uri.getQueryParameter("id")?.takeIf { uri.host == "play.google.com" }?.let {
        Uri.Builder().scheme("market").authority("details").appendQueryParameter("id", it).build()
    }
    for (each in listOfNotNull(market, uri)) {
        try {
            startActivity(Intent(Intent.ACTION_VIEW, each).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return
        } catch (_: ActivityNotFoundException) {
        }
    }
}
