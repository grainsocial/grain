package social.grain

import androidx.compose.runtime.Stable
import androidx.compose.runtime.mutableStateMapOf
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import place.hud.kit.data.Call
import place.hud.kit.data.EventLoop
import place.hud.kit.data.get
import place.hud.kit.data.lookup
import place.hud.kit.data.number

/**
 * The tabs' badges, as the web shell counts them (HUD's web/shell
 * Shell.svelte): each tab with a `badge` (Notifications, Messages) shows
 * the count its call answers, for the account the shell started as. None on
 * the tab on show ([shown]), whose list is on screen, and cleared as a tab
 * is chosen. Counted at first and as the app comes to the front
 * ([countAll]), each minute ([minute]: but a badge with `on` while the
 * app's event source answers), a moment after a procedure call ([countSoon]),
 * and a badge with `on` a moment after an entry of the source it fits
 * ([listen]). One count of a tab out at a time: one asked for meanwhile is
 * made once it answers. [ask] makes a call as the account and answers its
 * `structuredContent`; null where it fails, or the account changed.
 */
@Stable
class Badges(
    private val tabs: List<GrainConfig.Tab>,
    private val scope: CoroutineScope,
    private val shown: () -> Int,
    private val ask: suspend (Call) -> JsonElement?,
) {
    private val counts = mutableStateMapOf<Int, Int>()
    private val counting = HashSet<Int>()
    private val again = HashSet<Int>()
    private val soon = HashMap<Int, Job>()

    /** A tab's count: 0 for one without a badge, or none counted yet. */
    operator fun get(tab: Int): Int = counts[tab] ?: 0

    /** A tab chosen: what it counts is on screen. */
    fun clear(tab: Int) {
        counts.remove(tab)
    }

    /** A tab's badge, as its call answers it; the call failing, it stays as it was. */
    suspend fun count(tab: Int) {
        val badge = tabs.getOrNull(tab)?.badge ?: return
        if (!counting.add(tab)) {
            again += tab
            return
        }
        try {
            val answer = ask(badge.call)
            val found = (answer["response"] ?: answer)?.lookup(badge.count).number
            if (found != null) counts[tab] = if (tab == shown()) 0 else found.toInt()
        } finally {
            counting.remove(tab)
        }
        if (again.remove(tab)) count(tab)
    }

    /** Every badge counted. */
    fun countAll() {
        for (tab in tabs.indices) scope.launch { count(tab) }
    }

    /** The minute's counts: a badge with `on` only while the source does not answer ([sourced] false). */
    fun minute(sourced: Boolean) {
        tabs.forEachIndexed { tab, plan ->
            if (plan.badge != null && !(sourced && plan.badge.on != null)) scope.launch { count(tab) }
        }
    }

    /** A tab's badge counted [SOON_MS] from now, once for all asked meanwhile; every badge without a tab. */
    fun countSoon(tab: Int? = null) {
        if (tab == null) return tabs.indices.forEach(::countSoon)
        if (tabs.getOrNull(tab)?.badge == null || soon[tab]?.isActive == true) return
        soon[tab] = scope.launch {
            delay(SOON_MS)
            count(tab)
        }
    }

    /** Each badge with `on` counted soon after an answer of [loop]'s holding an entry it fits, or with `gap`. */
    fun listen(loop: EventLoop) {
        tabs.forEachIndexed { tab, plan ->
            plan.badge?.on?.let { on -> loop.listen(on) { countSoon(tab) } }
        }
    }

    companion object {
        /** How long after an entry, or a procedure call, a badge is counted: one count for a burst. */
        const val SOON_MS = 500L
    }
}
