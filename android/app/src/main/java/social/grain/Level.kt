package social.grain

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import place.hud.kit.data.Call
import place.hud.kit.data.Drawn
import place.hud.kit.data.HudClient
import place.hud.kit.data.HudError
import place.hud.kit.data.LastTree
import place.hud.kit.data.PermissionVia
import place.hud.kit.data.Skeleton
import place.hud.kit.data.Viewer
import place.hud.kit.data.get
import place.hud.kit.data.isTrue
import place.hud.kit.data.items
import place.hud.kit.data.str
import place.hud.kit.tree.barTitle
import place.hud.kit.tree.liftBar
import place.hud.kit.view.ViewContext
import java.util.concurrent.atomic.AtomicLong

/**
 * One level of a tab's stack, as the iOS app's: the call it draws (a tab
 * chosen in it swaps another in), what it answered (grown by each page
 * more), or until then its tree as the account last drew it (`LastTree`),
 * and whether it needed an account it was not made as. Its view context
 * lives as long as it does, so what a person did to its parts (a like, a
 * text opened in full) stays as they go back to it. Main thread only.
 */
@Stable
class Level(call: Call) {
    /** Who it is among the levels, as its screen's saved state is kept by. */
    val id: String = "level-${ids.incrementAndGet()}"

    var call: Call by mutableStateOf(call)
        private set

    /** The list its screen scrolls, while one is composed (not a tree that pages itself): what a re-tap of its tab reads, at the top or not. */
    var list: LazyListState? = null

    /** How many times it was asked back to its top, by a re-tap of its tab: its screen scrolls there each time. */
    var toTop: Int by mutableIntStateOf(0)
        private set

    /** Ask its screen to scroll its list to the top. */
    fun scrollToTop() {
        toTop += 1
    }

    /** What its call answered; while a swapped-in call is on its way, what the call before answered (`drawnCall`). */
    var drawn: Drawn? by mutableStateOf(null)
        private set

    /** The call whose answer is drawn. */
    var drawnCall: Call? = null
        private set

    /** How many times what is drawn changed: what a screen wires its context afresh by. */
    var answers: Int by mutableIntStateOf(0)
        private set

    /** Its call has been out longer than `Skeleton.DELAY_MS`. */
    var slow: Boolean by mutableStateOf(false)
        private set

    /** The tree it draws is being read afresh: a tree as last drawn, or a level shown again. */
    var refreshing: Boolean by mutableStateOf(false)
        private set

    /** Why reading what it draws afresh failed the last time, what is drawn left as it was; null once it answers. */
    var refreshError: String? by mutableStateOf(null)
        private set

    var loadingMore: Boolean by mutableStateOf(false)
        private set
    var moreError: String? by mutableStateOf(null)
        private set

    /** The account the latest result was made for; null for no one. */
    var viewer: Viewer? by mutableStateOf(null)
        private set
    var needsSignIn: Boolean by mutableStateOf(false)
        private set

    /**
     * Where the permission its call was last refused for want of comes from
     * (the kit's `HudError.Tool.via`): a permission set's, which the
     * account's server grants shortly, or one the app asks for itself, which
     * the account approves by signing in again. Its screen asks as
     * `PermissionAsk`. Null once it answers, or fails otherwise.
     */
    var permission: PermissionVia? by mutableStateOf(null)
        private set

    /** What its tree is drawn with: wired afresh with each answer. */
    val context = ViewContext()

    /** The posts this level has told its feed were seen. */
    val told = HashSet<String>()

    /** How many items the first page of what is drawn holds: those past them came a page more at a time. */
    private var firstPage = 0

    /** The calls a load is out for, each with the loads of it asked for meanwhile, which wait for its answer. */
    private val loading = HashMap<Call, MutableList<CompletableDeferred<Unit>>>()

    /** The call a tab's root draws being chosen still, from the account's data (Home's, the first feed pinned): its loads wait for it. */
    var choosing: Deferred<Call>? = null

    private fun draw(answer: Drawn, of: Call?) {
        drawnCall = of
        drawn = answer
        answers += 1
        // Each answer drawn is read anew: a list's `shown` (notifications marked seen) is called for it.
        context.read = answers
    }

    /** Whether it draws the answer of a call before its own, while that is on its way. */
    val swapping: Boolean get() = drawn != null && drawnCall != call

    /** Draw `call` in its place (a tab chosen in it), once `load` brings its answer: until then, what it drew stays. */
    fun swap(to: Call) {
        call = to
        slow = false
        refreshing = false
        refreshError = null
        moreError = null
    }

    /** Draw its call's tree as `account` (null, no one) last drew it, where one is kept, until its call answers afresh. */
    fun recall(account: String?) {
        val kept = LastTree.recall(call, account) ?: return
        val tree = Drawn.Tree(kept.ui)
        viewer = kept.viewer
        needsSignIn = false
        permission = null
        firstPage = tree.pageCount ?: 0
        draw(tree, call)
    }

    /** Its screen's title, as its tree's lifted `Bar` names it; null while it loads, or where its view names none. */
    val title: String?
        get() {
            val ui = (drawn as? Drawn.Tree)?.ui ?: return null
            val root = ui["root"] ?: return null
            return liftBar(root).second?.let(::barTitle)
        }

    /** Whether its tree's `Tabs` strip (the first found depth-first, as the web shell's `inStrip`) offers this screen itself, its tab `selected`: a feed of Home's strip, as a pinned camera's. */
    val inStrip: Boolean
        get() {
            val ui = (drawn as? Drawn.Tree)?.ui ?: return false
            val strip = stripOf(ui["root"]) ?: return false
            return strip["p"].items("items").any { it["selected"].isTrue }
        }

    /** Whether its strip offers this screen itself (`inStrip`) and `root` beside it, as the web shell's `swappedTab`: Following, Home's strip over it ending with it, offers Home's root. */
    fun offers(root: Call): Boolean {
        if (!inStrip) return false
        val ui = (drawn as? Drawn.Tree)?.ui ?: return false
        val strip = stripOf(ui["root"]) ?: return false
        return strip["p"].items("items").any { Call.of(it["open"]["call"]) == root }
    }

    private fun stripOf(node: JsonElement?): JsonElement? =
        if (node.str("c") == "Tabs") node else node.items("k").firstNotNullOfOrNull(::stripOf)

    /**
     * Call it afresh, its answer drawn only while it still draws that call
     * (no tab chosen since), its tree kept as its screen's last
     * (`LastTree`) and its shape as its skeleton; past `Skeleton.DELAY_MS`
     * it is `slow`. Where none of its own is drawn, its tree as last drawn
     * is, where one is kept. A tree of its call drawn is `refreshing` until
     * the answer comes, and stays where the call fails. A load already out
     * for its call is waited for. A tab's root whose call is being chosen
     * waits for it first and draws what it chose. With [retry], a person
     * asked for it again (a permission's Try again), which the call says
     * (`place.hud/retry`).
     */
    suspend fun load(client: HudClient, retry: Boolean = false) {
        choosing?.let { choice ->
            val chosen = choice.await()
            choosing = null
            if (chosen != call) swap(chosen)
        }
        val asked = call
        loading[asked]?.let { waiting ->
            val done = CompletableDeferred<Unit>()
            waiting += done
            done.await()
            return
        }
        val account = client.session?.did
        if (drawnCall != asked) recall(account)
        val revalidating = drawnCall == asked && drawn is Drawn.Tree
        loading[asked] = mutableListOf()
        refreshing = revalidating
        coroutineScope {
            val timer = launch {
                delay(Skeleton.DELAY_MS)
                if (call == asked) slow = true
            }
            try {
                val sent = System.currentTimeMillis()
                val result = client.call(asked, retry)
                if (call != asked) return@coroutineScope
                val fresh = Drawn.of(result)
                // Refused for want of a permission: asked for in place of what was drawn, a tree as last drawn or not.
                val wanted = if (result.isError) result.failure().via else null
                if (revalidating && wanted == null && fresh is Drawn.Error) {
                    refreshError = fresh.message
                    return@coroutineScope
                }
                viewer = if (result.isError) null else result.viewer
                needsSignIn = false
                permission = wanted
                refreshError = null
                show(fresh, asked, account, sent)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (call != asked) return@coroutineScope
                needsSignIn = e is HudError.SignIn
                val message = e.message ?: "Couldn't reach the server."
                if (revalidating && !needsSignIn) {
                    refreshError = message
                    return@coroutineScope
                }
                if (needsSignIn) viewer = null
                permission = null
                show(Drawn.Error(message), asked, account, System.currentTimeMillis())
            } finally {
                timer.cancel()
                // Those waiting for it go on, whatever call it draws by now.
                loading.remove(asked)?.forEach { it.complete(Unit) }
                if (call == asked) {
                    slow = false
                    refreshing = false
                }
            }
        }
    }

    /** Read it again, its answer drawn in place once it came; a failure thrown in the server's words, what is drawn left as it was. */
    suspend fun reload(client: HudClient) {
        val asked = call
        val sent = System.currentTimeMillis()
        val result = client.call(asked)
        val fresh = Drawn.of(result)
        if (fresh is Drawn.Error) throw HudError.Tool(fresh.message)
        if (call != asked) return
        viewer = result.viewer
        needsSignIn = false
        permission = null
        refreshError = null
        show(fresh, asked, client.session?.did, sent)
    }

    /**
     * Draw `call`'s answer as `account` asked it (at `sent`). A tree is kept
     * as its screen's last, and its shape as its skeleton. In place of a
     * tree of the same call, the pages loaded past its first stay after the
     * fresh first page, so the list stays as long and where it was scrolled.
     */
    private suspend fun show(answer: Drawn, call: Call, account: String?, sent: Long) {
        val made = viewer
        var shown = answer
        if (answer is Drawn.Tree) {
            val first = answer.pageCount ?: 0
            val before = drawn
            if (drawnCall == call && before != null) shown = before.refreshed(answer, firstPage)
            firstPage = first
        }
        draw(shown, call)
        // Drawn first; kept as its screen's skeleton and last tree after, the whole answer read away from the main thread.
        if (answer is Drawn.Tree) {
            Skeleton.remember(call, answer.ui)
            LastTree.remember(call, account, answer.ui, made, sent)
        }
    }

    /** A page more, its tree's `next`; dropped where another call's answer is drawn by the time it comes. */
    suspend fun loadMore(client: HudClient) {
        val before = drawn ?: return
        val next = before.nextPage ?: return
        if (loadingMore) return
        val of = drawnCall
        loadingMore = true
        moreError = null
        try {
            val page = Drawn.of(client.call(next))
            if (drawnCall != of) return
            val grown = drawn?.appending(page)
            when {
                page is Drawn.Error -> moreError = page.message
                grown != null -> draw(grown, of)
                else -> moreError = "The next page is not of this list."
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (drawnCall == of) moreError = e.message ?: "Couldn't load more."
        } finally {
            loadingMore = false
        }
    }

    /** Its tree's `ui`, where a tree is drawn. */
    val ui: JsonObject? get() = (drawn as? Drawn.Tree)?.ui

    private companion object {
        val ids = AtomicLong()
    }
}
