package social.grain

import android.content.Context
import android.content.SharedPreferences
import android.net.Uri
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.SnapshotStateList
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import place.hud.kit.data.AccountSession
import place.hud.kit.data.AuthServer
import place.hud.kit.data.Call
import place.hud.kit.data.EventLoop
import place.hud.kit.data.HudClient
import place.hud.kit.data.HudError
import place.hud.kit.data.HudJson
import place.hud.kit.data.Interactions
import place.hud.kit.data.KeystoreSessionStore
import place.hud.kit.data.LastTree
import place.hud.kit.data.Push
import place.hud.kit.data.Route
import place.hud.kit.data.SchemeChoice
import place.hud.kit.data.SignInCancelled
import place.hud.kit.data.SignInRequest
import place.hud.kit.data.WebSignIn
import place.hud.kit.data.get
import place.hud.kit.data.json
import place.hud.kit.data.lookup
import place.hud.kit.data.number
import place.hud.kit.data.string
import place.hud.kit.tree.AudioPlayer
import place.hud.kit.view.HostAccount
import place.hud.kit.view.HostAccounts
import place.hud.kit.view.Pages
import place.hud.kit.tree.opensAtForm
import java.lang.ref.WeakReference

/**
 * The app's state, as the web shell's and the iOS app's: the server it
 * calls, the accounts kept on the device and the one in use, if any, the
 * tab chosen, and each tab's stack: its root, the tab's call (its guest
 * call signed out), and the levels opened over it. Signing in or out, or
 * switching accounts, starts every tab afresh. Main thread only.
 */
@Stable
class Shell(context: Context, val config: GrainConfig, device: Push.Device) {
    private val app: Context = context.applicationContext
    private val prefs: SharedPreferences = app.getSharedPreferences("grain", Context.MODE_PRIVATE)
    private val store = KeystoreSessionStore(app)

    /** What the shell's work runs in: it lives as long as the app. */
    val scope = MainScope()

    /**
     * Push, as the app file's `push` declares it: the device registered as
     * the account signed in (`start`), unregistered as it before it leaves,
     * a tapped notification opening its path.
     */
    val push: Push? = config.push?.let { plan -> Push(plan, app.packageName, Push.Prefs(app), device).also { it.open = ::openPath } }

    /**
     * The HUD server whose tools are called: the build's (`-Pserver`, else
     * the next grain.social's preview for a debug build, grain.social for a
     * release); in a debug build, one an intent named since (`--es
     * server <url>`). A release build takes no server but its own, and
     * drops one a debug build kept.
     */
    var serverURL: String = keptServer() ?: BuildConfig.SERVER
        private set

    private fun keptServer(): String? {
        if (BuildConfig.DEBUG) return prefs.getString("server", null)
        prefs.edit().remove("server").apply()
        return null
    }

    /** What a view's player plays through: one for the app. */
    val player = AudioPlayer(app)

    /** The activity on show, for what opens over it (a Custom Tab, signing in). */
    private var activity = WeakReference<ComponentActivity>(null)

    /** The account calls are made as; null for no one. */
    var session: AccountSession? by mutableStateOf(null)
        private set
    var selected: Int by mutableIntStateOf(0)
        private set

    /** Each tab's root level; null where it needs an account. */
    val roots: SnapshotStateList<Level?> = mutableStateListOf()

    /** Each tab's root call as chosen, signed in, by its `first`; its own call until that answers. */
    private val chosen = ArrayList<Call?>()

    /** A root chosen afresh for the tab on show with levels over its root, by its place: taken once its stack is back at its root. */
    private val pending = HashMap<Int, Call>()

    /** Where a tab's stack was before a call took its root's place (`openInRoot`), by its place: its root and the levels over it, gone back to from its root, as the web's history goes back to My feeds. */
    private val before = mutableStateMapOf<Int, Pair<Level?, List<Level>>>()

    /** Each tab's levels over its root. */
    val paths: List<SnapshotStateList<Level>> = config.tabs.map { mutableStateListOf() }

    /** People's stories, paged through over the tabs. */
    var stories: Stories? by mutableStateOf(null)
        private set

    /** A call shown as a sheet over what is open (a story's comments). */
    var sheet: SheetLevel? by mutableStateOf(null)

    /** Each tab's badge, counted as the account the tabs started as (`start`); none signed out. */
    var badges: Badges by mutableStateOf(Badges(config.tabs, scope, { selected }) { null })
        private set

    /**
     * The app file's event source asked for the account signed in, while
     * the app is in front (`runEvents`); null signed out, or where the app
     * names none. Its entries count the badges with `on` again, and read
     * again the screen on show whose tree has `events` (`LevelBody`).
     */
    var events: EventLoop? by mutableStateOf(null)
        private set

    /** The scheme the account chose: dark or light forced; null, the device's, as it is signed out. */
    var preferredDark: Boolean? by mutableStateOf(null)
        private set

    /** Whether signing in shows. */
    var askingSignIn: Boolean by mutableStateOf(false)
    var signingIn: Boolean by mutableStateOf(false)
        private set

    /** Why the last sign-in did not happen. */
    var signInError: String? by mutableStateOf(null)

    /**
     * The accounts kept on the device, as Settings' Accounts lists them: in
     * the order they were first kept here, each with its picture, name and
     * handle as its own profile answered (`rows`), else the handle kept.
     */
    var accounts: List<HostAccount> by mutableStateOf(emptyList())
        private set

    /** Each account's row as its own profile answered it, read with its own tokens, by DID, and until when (epoch ms) it is drawn without being read again. */
    private val rows = HashMap<String, Pair<HostAccount, Long>>()

    /** How many times every tab started afresh: the tabs are drawn anew each time, so no screen keeps what it held as the account before. */
    var starts: Int by mutableIntStateOf(0)
        private set

    val feedback = Interactions(scope) { feed, interactions ->
        val result = client.call(Call("send_interactions", json("feed" to feed, "interactions" to JsonArray(interactions))))
        if (result.isError) throw HudError.Tool(result.text.ifEmpty { "send_interactions failed." })
        (result.structuredContent["sent"].number ?: 0.0).toInt() to result.structuredContent["reason"].string
    }

    init {
        session = AccountSession.restore(store, serverURL, ended = ::ended)
        start()
    }

    val client: HudClient get() = HudClient(serverURL, session)
    val signedIn: Boolean get() = session != null

    /** The activity now on show, or gone (null). */
    fun attach(activity: ComponentActivity?) {
        this.activity = WeakReference(activity)
    }

    /**
     * Use the server `url` (an intent's `server`), kept for the next
     * launches; an empty one goes back to the build's. Every tab starts
     * afresh as the account kept for it, if any. A debug build's only: a
     * release build ignores it, so no other app can point it elsewhere.
     */
    fun useServer(url: String) {
        if (!BuildConfig.DEBUG) return
        val chosen = url.trim().ifEmpty { BuildConfig.SERVER }
        if (chosen == serverURL) return
        if (url.isBlank()) prefs.edit().remove("server").apply() else prefs.edit().putString("server", chosen).apply()
        serverURL = chosen
        session = AccountSession.restore(store, serverURL, ended = ::ended)
        start()
    }

    /**
     * Every tab from its root, as the account (or no one) sees it, no
     * screen's last tree kept from before, and every screen drawn anew
     * (`starts`), a tab with `first` from the root the account's data
     * chooses, which its root level waits for before it draws; the accounts
     * kept listed afresh; signed in, the device registered for push as the
     * account (asking leave to notify the first time), as iOS does.
     */
    private fun start() {
        LastTree.clear()
        pending.clear()
        before.clear()
        chosen.clear()
        chosen += config.tabs.map { it.root(signedIn) }
        val session = session
        roots.clear()
        roots += config.tabs.mapIndexed { tab, plan ->
            val call = plan.root(signedIn) ?: return@mapIndexed null
            val root = Level(call)
            if (session != null && plan.first != null) {
                root.choosing = scope.async {
                    val found = chosenRoot(tab)
                    if (this@Shell.session === session) chosen[tab] = found
                    found
                }
            }
            root
        }
        paths.forEach { it.clear() }
        stories = null
        sheet = null
        starts += 1
        startAccount()
    }

    /**
     * What the account in use (or no one) brings beside the tabs: the
     * accounts kept listed afresh, the badges counted and the event source
     * asked as it, its scheme, and signed in, the device registered for push
     * as the account. Signed in again as the same account (a permission
     * approved), only this starts afresh, the tabs left as they are.
     */
    private fun startAccount() {
        val session = session
        listAccounts()
        readAccounts()
        preferredDark = null
        badges = Badges(config.tabs, scope, { selected }) { call ->
            if (session == null) return@Badges null
            val result = runCatching { HudClient(serverURL, session).call(call) }.getOrNull()
            result?.structuredContent?.takeIf { !result.isError && this.session === session }
        }
        events = session?.let { session ->
            config.events?.let { source ->
                EventLoop(source, { call ->
                    val result = HudClient(serverURL, session).call(call)
                    if (result.isError) throw HudError.Tool(result.text.ifEmpty { "${call.name} failed." })
                    result.structuredContent
                })
            }
        }
        events?.let(badges::listen)
        badges.countAll()
        scope.launch { refreshScheme() }
        if (push != null && session != null) {
            val client = HudClient(serverURL, session)
            scope.launch { push.signedIn(client) }
        }
    }

    /**
     * The root a tab's `first` chooses from the account's data, signed in:
     * the screen of the first feed pinned that a route has; its own call
     * signed out, or where the query fails or chooses none.
     */
    private suspend fun chosenRoot(tab: Int): Call {
        val plan = config.tabs[tab]
        val first = plan.first ?: return plan.call
        val session = session ?: return plan.call
        val result = runCatching { HudClient(serverURL, session).call(first.call) }.getOrNull()
        if (result == null || result.isError) return plan.call
        return first.root(result.structuredContent, plan.call, plan.path, config.routes) ?: plan.call
    }

    /**
     * After `method` (Grain's preferences set: My feeds reordered), the root
     * of each tab whose `first.after` it is chosen again: a tab not on show,
     * or at its root, takes it at once; the tab on show with levels over its
     * root once they are gone back from.
     */
    suspend fun rechoose(after: String) {
        val session = session ?: return
        config.tabs.forEachIndexed { tab, plan ->
            if (plan.first?.after != after) return@forEachIndexed
            val call = chosenRoot(tab)
            if (this.session !== session) return
            pending.remove(tab)
            if (call == chosen[tab]) return@forEachIndexed
            if (tab == selected && paths[tab].isNotEmpty()) pending[tab] = call else take(call, tab)
        }
    }

    /** A root chosen afresh, taken by its tab: its stack starts at it, drawn as the account last drew it, where that is kept, until it answers. */
    private fun take(call: Call, tab: Int) {
        chosen[tab] = call
        roots[tab] = level(call)
        before.remove(tab)
    }

    /** The tab's stack now at its root: a root chosen meanwhile is taken. */
    private fun atRoot(tab: Int) {
        if (paths[tab].isNotEmpty()) return
        pending.remove(tab)?.let { take(it, tab) }
    }

    /**
     * Choose a tab, as Instagram and Bluesky do: another tab shows as it was
     * left; the one on screen again goes back to its root, as it was
     * scrolled, and at its root scrolls to its top. At the top, nothing:
     * pulling refreshes.
     */
    fun choose(tab: Int) {
        badges.clear(tab)
        val root = roots.getOrNull(tab)
        val list = root?.list
        val atTop = list == null || (list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset == 0)
        when (retap(onTab = tab == selected, pushed = paths[tab].isNotEmpty(), atTop = atTop)) {
            Retap.Switch -> selected = tab
            Retap.PopToRoot -> {
                scope.launch { feedback.flush() }
                paths[tab].clear()
                atRoot(tab)
            }
            Retap.ScrollToTop -> root?.scrollToTop()
            Retap.Stay -> {}
        }
    }

    /** Go back one level on the tab on show, or from a root a call took (`openInRoot`) to where it was opened; false where neither is. */
    fun back(): Boolean {
        val path = paths[selected]
        if (path.isEmpty()) {
            val (root, levels) = before.remove(selected) ?: return false
            roots[selected] = root
            path += levels
            return true
        }
        scope.launch { feedback.flush() }
        path.removeAt(path.lastIndex)
        atRoot(selected)
        return true
    }

    /** Whether Back goes anywhere on the tab on show: a level over its root, or where a call taking its root was opened. */
    val canGoBack: Boolean
        get() = paths[selected].isNotEmpty() || selected in before

    /**
     * Open a call over the tab's stack, its tree as last drawn at once,
     * where one is kept; a story's (a `pager` route's call) as the one page
     * of the stories, over the tab. What the level on top told its feed
     * goes first.
     */
    fun open(call: Call, tab: Int) {
        if (Route.pager(call, config.routes)) return openStories(Pages(listOf(call), 0), tab)
        scope.launch { feedback.flush() }
        paths[tab] += level(call)
    }

    /**
     * Open a call a view asks for in its tab's root's place (`root`, My
     * feeds' feeds): over the tab's stack, as `open` does, and once it
     * answers, where it is still on top and its strip offers it and the
     * tab's root (`Level.offers`), it is chosen there, as the strip's tab
     * is: it is the tab's root, and the root and levels it was opened over
     * are kept for Back, as the web shell's `chosenInRoot`. Else it stays
     * pushed.
     */
    fun openInRoot(call: Call, tab: Int) {
        open(call, tab)
        val level = paths[tab].lastOrNull()?.takeIf { it.call == call } ?: return
        scope.launch {
            level.load(client)
            val root = chosen[tab] ?: config.tabs[tab].root(signedIn) ?: return@launch
            if (paths[tab].lastOrNull() !== level || !level.offers(root)) return@launch
            before[tab] = roots[tab] to paths[tab].dropLast(1)
            roots[tab] = level
            paths[tab].clear()
        }
    }

    /** A level of `call`, drawing its tree as the account last drew it, where one is kept, until its call answers afresh. */
    private fun level(call: Call): Level = Level(call).also { it.recall(session?.did) }

    /**
     * Open a path of the app's routes (a grain.social link's, a tapped
     * notification's) over the tab its route names, else the first, with
     * nothing covering it; a story's (a `pager` route's) as the one page of
     * the stories over the screen its route's `under` is, opened first on
     * that screen's tab. A path no route has opens nothing. An account its
     * call names by DID that the path names by handle is resolved first.
     */
    fun openPath(path: String) {
        scope.launch {
            val screen = Route.screen(path, config.routes, ::resolveActor) ?: return@launch
            val under = if (screen.pager) screen.under?.let { Route.screen(it, config.routes) } else null
            val tab = (under ?: screen).tab?.let { label -> config.tabs.indexOfFirst { it.label == label }.takeIf { it >= 0 } } ?: 0
            sheet = null
            closeStories()
            selected = tab
            if (under != null) open(under.call, tab)
            open(screen.call, tab)
        }
    }

    /** A handle's DID, as HUD's `describe_repo` resolves it; the handle as it is where it cannot. */
    private suspend fun resolveActor(actor: String): String {
        val result = runCatching { client.call(Call("describe_repo", json("actor" to actor))) }.getOrNull()
        if (result == null || result.isError) return actor
        return result.structuredContent["did"].string ?: actor
    }

    /** Show a call as a sheet over what is open: the tab's stack, or the stories, which stay as they are, held, while it is up. */
    fun openSheet(call: Call, tab: Int) {
        scope.launch { feedback.flush() }
        sheet = SheetLevel(level(call), tab, overStories = stories != null)
    }

    /** What opens from inside a sheet: the sheet and the stories close, and it opens on the tab's stack; a story's, as the stories. */
    fun openFromSheet(call: Call, tab: Int) {
        sheet = null
        if (!Route.pager(call, config.routes)) closeStories()
        open(call, tab)
    }

    /**
     * Ask the app's event source while the app is in front: the activity
     * runs this while started, and it is cancelled as the app leaves (push
     * covers the background). The loop of the account the tabs started as,
     * another's in its place as they start afresh.
     */
    suspend fun runEvents() {
        snapshotFlow { events }.collectLatest { it?.run() }
    }

    /** Ask which scheme the account chose, as the app's `scheme` says, signed in; signed out, the device's; the call failing, it stays as it was. */
    suspend fun refreshScheme() {
        val session = session
        val scheme = config.scheme
        if (session == null || scheme == null) {
            preferredDark = null
            return
        }
        val result = runCatching { HudClient(serverURL, session).call(scheme.call) }.getOrNull() ?: return
        if (result.isError || this.session !== session) return
        val answer = result.structuredContent["response"] ?: result.structuredContent
        preferredDark = SchemeChoice.dark(answer, scheme.at)
    }

    /**
     * A tab chosen in a view: its call drawn in that level's place. The
     * level stays, what it drew drawn until the call answers, so the
     * screen's head (its tabs, the stories strip) stays where it is.
     */
    fun replace(level: Level, call: Call) {
        scope.launch { feedback.flush() }
        level.swap(call)
        val client = client
        scope.launch { level.load(client) }
    }

    /**
     * A level read again after its own write (an action that reloads, as a
     * camera's Pin). One in a tab's root place by its strip (a feed chosen
     * in Home's strip) that the write takes out of the strip (unpinned)
     * becomes a screen pushed over the tab's root, its back and title
     * drawn, as the web shell's `unswapped`; a level pushed stays pushed.
     */
    suspend fun reload(level: Level) {
        val wasInStrip = level.inStrip
        level.reload(client)
        if (!wasInStrip || level.inStrip) return
        val tab = roots.indexOfFirst { it === level }
        if (tab < 0) return
        val root = chosen[tab] ?: config.tabs[tab].root(signedIn) ?: return
        if (root == level.call) return
        roots[tab] = level(root)
        paths[tab].add(0, level)
        before.remove(tab)
    }

    /**
     * An action that leaves has written on `level`'s screen (a gallery
     * deleted): pushed, it goes, with any over it, and the level it came
     * from reads afresh; a tab's root reads afresh.
     */
    fun leave(level: Level, tab: Int) {
        scope.launch { feedback.flush() }
        val path = paths[tab]
        val at = path.indexOf(level)
        val below = if (at >= 0) {
            while (path.size > at) path.removeAt(path.lastIndex)
            path.lastOrNull() ?: roots[tab]
        } else {
            if (roots[tab] === level) level else null
        } ?: return
        atRoot(tab)
        val client = client
        scope.launch { below.load(client) }
    }

    /**
     * The account wrote on `level`'s screen: the trees it drew are let go,
     * and the levels under it on its tab's stack (under a sheet, the tab's
     * top) read afresh at once. Every other level reads afresh as it shows.
     */
    fun wrote(level: Level, tab: Int) {
        LastTree.forget(session?.did)
        val stack = listOfNotNull(roots[tab]) + paths[tab]
        val at = stack.indexOf(level)
        val under = if (at >= 0) stack.subList(0, at) else stack.takeLast(1)
        val client = client
        for (below in under) if (below !== level) scope.launch { below.load(client) }
    }

    /** Open a tapped link: one to the app's own site as its screen, over the tab it was tapped in; any other in a Custom Tab. */
    fun openLink(url: String) {
        val screen = ownScreen(url)
        if (screen != null) {
            val tab = sheet?.tab ?: selected
            if (sheet != null) return openFromSheet(screen.call, tab)
            closeStories()
            return open(screen.call, tab)
        }
        browse(url)
    }

    /** A page in a Custom Tab over the app. */
    fun browse(url: String) {
        val activity = activity.get() ?: return
        runCatching { CustomTabsIntent.Builder().setShowTitle(true).build().launchUrl(activity, Uri.parse(url)) }
            .onFailure { Log.w(TAG, "no browser for $url", it) }
    }

    /** The screen a link to the app's own site is; null for another site's, or a path the app has no screen for. */
    private fun ownScreen(url: String): Route.Screen? {
        val uri = Uri.parse(url)
        val host = uri.host ?: return null
        if (uri.scheme != "https" || (host != config.domain && host != "www.${config.domain}")) return null
        val query = uri.encodedQuery?.let { "?$it" } ?: ""
        return Route.screen((uri.encodedPath ?: "/") + query, config.routes)
    }

    /** Ask to sign in: over the tabs, the stories closed first. */
    fun askSignIn() {
        closeStories()
        signInError = null
        askingSignIn = true
    }

    /** Page through people's stories over the tabs, from the one opened. */
    fun openStories(pages: Pages, tab: Int) {
        scope.launch { feedback.flush() }
        stories = Stories(pages, tab)
    }

    /** Close the stories, and a sheet over them. */
    fun closeStories() {
        if (stories == null) return
        scope.launch { feedback.flush() }
        if (sheet?.overStories == true) sheet = null
        stories = null
    }

    /** What a session tells when it ends: the app goes on as the account used before it, else signed out; another account's leaves the accounts listed. */
    private fun ended(gone: AccountSession) {
        if (session !== gone) {
            listAccounts()
        } else {
            session = AccountSession.restore(store, serverURL, ended = ::ended)
            start()
        }
    }

    /** The accounts as Settings' `Accounts` draws them, switching and adding through the shell; null signed out. */
    val hostAccounts: HostAccounts?
        get() {
            val session = session ?: return null
            return HostAccounts(accounts, session.did, use = { did -> scope.launch { use(did) } }, add = { askSignIn() })
        }

    /** Go on as another account kept on the device: what feeds were told goes first, and the device's push token is unregistered as the account in use; then every tab starts afresh as it, registered for push as it. */
    suspend fun use(did: String) {
        val before = session ?: return
        if (did == before.did) return
        feedback.flush()
        if (session !== before) return
        val found = AccountSession.restore(store, serverURL, did = did, ended = ::ended) ?: return listAccounts()
        push?.signingOut()
        session = found
        start()
    }

    /** Where the order the accounts were first kept in is kept, by the server's origin: DIDs, no secret. */
    private val orderKey: String get() = "accounts.order " + (AuthServer.origin(serverURL) ?: serverURL)

    /** The accounts kept, listed afresh in the order they were first kept, each its row as read, else its handle as kept. */
    private fun listAccounts() {
        val kept = AccountSession.kept(store, serverURL)
        val dids = kept.map { it.did }.toSet()
        val order = prefs.getString(orderKey, null)?.let { saved ->
            runCatching { HudJson.parseToJsonElement(saved) }.getOrNull()?.let { it as? JsonArray }?.mapNotNull { it.string }
        }.orEmpty().filter { it in dids }.toMutableList()
        order += kept.reversed().map { it.did }.filter { it !in order }
        prefs.edit().putString(orderKey, JsonArray(order.map(::JsonPrimitive)).toString()).apply()
        rows.keys.retainAll(dids)
        val handles = kept.associate { it.did to it.handle }
        accounts = order.map { did -> rows[did]?.first ?: HostAccount(did, handles[did]) }
    }

    /**
     * Read each account's row, as the app file's `frame.account.picture`
     * says, with its own tokens: the one in use's each time the tabs start,
     * another's once its row is older than `ROW_LIFE`. One whose read fails
     * keeps the row it had.
     */
    private fun readAccounts() {
        val plan = config.accountPicture ?: return
        val current = session ?: return
        val now = System.currentTimeMillis()
        for (account in accounts) {
            if (account.did != current.did && (rows[account.did]?.second ?: 0) >= now) continue
            val reader = if (account.did == current.did) current else AccountSession.restore(store, serverURL, account.did, inUse = false, ended = ::ended)
            reader ?: continue
            scope.launch {
                val result = runCatching { HudClient(serverURL, reader).call(plan.call) }.getOrNull() ?: return@launch
                if (result.isError) return@launch
                // Signed out of meanwhile: no row kept for it.
                val at = accounts.indexOfFirst { it.did == account.did }.takeIf { it >= 0 } ?: return@launch
                val row = row(account.did, result.structuredContent, plan, account.handle)
                rows[account.did] = row to System.currentTimeMillis() + ROW_LIFE
                accounts = accounts.toMutableList().also { it[at] = row }
            }
        }
    }

    /**
     * Sign in to the server as `handle` (or a DID), in a Custom Tab, the
     * handle sent as the request's `login_hint`; or, with `create`, as a new
     * account made at the server's sign-up PDS (`prompt=create`): every tab
     * then starts afresh as the account. With `again`, the account in use
     * signs in again (a permission it is to approve): signed in as it, the
     * tabs stay as they are and `again`'s screen is read afresh.
     */
    fun signIn(handle: String = "", create: Boolean = false, again: Level? = null) {
        if (signingIn) return
        val activity = activity.get() ?: return
        signingIn = true
        signInError = null
        val was = session?.did
        scope.launch {
            try {
                val hint = handle.trim().removePrefix("@")
                val auth = AuthServer.discover(serverURL)
                val request = SignInRequest(auth, AuthServer.redirect(app.packageName), hint, create)
                val callback = WebSignIn.authenticate(activity, request.url, request.redirect)
                val tokens = auth.exchange(request.code(callback), request, store.keys)
                val same = again != null && tokens.did == was
                if (session != null && !same) {
                    feedback.flush()
                    // The account signed in until now stops getting this device's pushes.
                    push?.signingOut()
                }
                val kept = if (same) accounts.firstOrNull { it.did == was }?.handle else null
                val named = kept ?: if (create || hint.isEmpty() || hint.startsWith("did:")) null else hint.lowercase()
                session = AccountSession.start(store, auth, tokens, named, ::ended)
                askingSignIn = false
                if (same && again != null) {
                    startAccount()
                    again.load(client)
                } else {
                    start()
                }
            } catch (_: SignInCancelled) {
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                signInError = e.message ?: "Couldn't sign in."
            } finally {
                signingIn = false
            }
        }
    }

    /** Sign the account in use in again, its DID the hint, so its server asks it to approve the app's permissions as they are now, back on `level`'s screen: what a screen refused for a permission the app asks for itself offers (`PermissionAsk`'s Sign in again). */
    fun signInAgain(level: Level) {
        val did = session?.did ?: return askSignIn()
        signIn(did, again = level)
    }

    /** Sign out: what feeds were told goes first, and the device's push token is unregistered as the account; then the session is revoked and dropped (`ended`). */
    fun signOut() {
        val session = session ?: return
        scope.launch {
            feedback.flush()
            push?.signingOut()
            session.signOut()
        }
    }

    companion object {
        private const val TAG = "shell"

        /** How long an account's row is drawn without being read again, as the web's. */
        private const val ROW_LIFE = 600_000L

        /** An account's row from its own profile's answer: its picture (an https URL), name and handle where the plan's paths find them, else the handle kept. */
        fun row(did: String, answer: JsonElement?, plan: GrainConfig.AccountPicture, kept: String?): HostAccount {
            val data = answer["response"] ?: answer
            fun text(path: String?): String? = path?.let { data?.lookup(it) }?.string?.takeIf { it.isNotEmpty() }
            val picture = text(plan.at)?.takeIf { it.startsWith("https://") }
            return HostAccount(did, text(plan.handle) ?: kept, text(plan.name), picture)
        }
    }
}

/** A call shown as a sheet: its level, the tab what opens from it opens in, and whether it is over the stories (else over the tabs). */
class SheetLevel(val level: Level, val tab: Int, val overStories: Boolean)

/**
 * People's stories, as a `pages` list (Grain's stories strip) opened them,
 * or one story's screen alone (a `pager` route's call): one page per call,
 * each read as a level, and the one in front. Only the page tapped may
 * open the form its call opens at (Your story's `compose`, with none), and
 * only until it is left. Where it does, no stories are drawn: that form
 * alone is (`alone`), over the tabs, and it closing, sent or not, closes
 * them, as Grain's Your story with none goes to the camera and back.
 */
@Stable
class Stories(pages: Pages, val tab: Int) {
    val levels: List<Level> = pages.calls.map(::Level)

    /** The page tapped, as the stories opened. */
    val first: Int = pages.at.coerceIn(0, maxOf(levels.size - 1, 0))

    /** Whether the page tapped was left: from then on, no page opens a form by itself. */
    var leftFirst: Boolean by mutableStateOf(false)
        private set

    /** Whether the page tapped's call opens at a form (its `compose`). */
    private val composes: Boolean = levels.getOrNull(first)?.call?.args?.get("compose") != null

    /**
     * Whether the page tapped is drawn as its form alone: its call opens at
     * one, and until it answers afresh (not its tree as last drawn, which
     * may be either), it may be only that; once it has, where it is.
     */
    val alone: Boolean
        get() {
            if (!composes || leftFirst) return false
            val level = levels[first]
            val drawn = level.drawn ?: return true
            if (level.refreshing || level.swapping) return true
            return drawn.opensAtForm
        }

    /** Paged to `to`: leaving the page tapped, no page opens a form by itself again. */
    fun moved(to: Int) {
        if (to != first) leftFirst = true
    }
}
