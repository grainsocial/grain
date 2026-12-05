package social.grain

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import place.hud.kit.data.ActionCall
import place.hud.kit.data.Call
import place.hud.kit.data.Drawn
import place.hud.kit.data.EmptyObject
import place.hud.kit.data.HudError
import place.hud.kit.data.Interactions
import place.hud.kit.data.LastTree
import place.hud.kit.data.PermissionVia
import place.hud.kit.data.Skeleton
import place.hud.kit.data.events
import place.hud.kit.data.get
import place.hud.kit.data.isTrue
import place.hud.kit.data.json
import place.hud.kit.data.merged
import place.hud.kit.data.string
import place.hud.kit.data.with
import place.hud.kit.support.HudColors
import place.hud.kit.support.HudType
import place.hud.kit.support.Space
import place.hud.kit.tree.BarItems
import place.hud.kit.tree.LocalListBleed
import place.hud.kit.tree.LocalStackRoot
import place.hud.kit.tree.liftBar
import place.hud.kit.view.Hosted
import place.hud.kit.view.LocalViewContext
import place.hud.kit.view.Pages
import place.hud.kit.view.PermissionAsk
import place.hud.kit.view.ResultView
import place.hud.kit.view.SkeletonView
import place.hud.kit.view.ViewContext
import place.hud.kit.view.resultItems

/** Where what opens from a level's screen goes: pushed on its tab (`open`), asked for in its tab's root's place (`root`: My feeds' feeds), swapped in (`replace`), the stories (`pages`), a sheet, closing it after an action that leaves (`leave`), and what the account wrote (`wrote`). */
class Wiring(
    val open: (Call) -> Unit,
    val replace: (Call) -> Unit,
    val pages: ((Pages) -> Unit)?,
    val sheet: ((Call) -> Unit)?,
    val leave: () -> Unit,
    val wrote: () -> Unit,
    val root: ((Call) -> Unit)? = null,
) {
    companion object {
        /** A level on a tab's stack: what opens from it is pushed on it, or chosen in its root's place where it asks so and its strip offers it there. */
        fun tab(shell: Shell, level: Level, tab: Int) = Wiring(
            open = { shell.open(it, tab) },
            replace = { shell.replace(level, it) },
            pages = { shell.openStories(it, tab) },
            sheet = { shell.openSheet(it, tab) },
            leave = { shell.leave(level, tab) },
            wrote = { shell.wrote(level, tab) },
            root = { shell.openInRoot(it, tab) },
        )

        /** A level in a sheet: what opens from it opens on the tab's stack, the sheet and the stories closed. */
        fun sheet(shell: Shell, level: Level, tab: Int) = Wiring(
            open = { shell.openFromSheet(it, tab) },
            replace = { shell.replace(level, it) },
            pages = null,
            sheet = { shell.openSheet(it, tab) },
            leave = { shell.sheet = null },
            wrote = { shell.wrote(level, tab) },
        )
    }
}

/** What a level draws now, its context wired for it, and its `Bar` lifted out for the screen's top bar. */
class Shown(val drawn: Drawn?, val body: Drawn?, val bar: JsonElement?)

/**
 * A level's answer as its screen draws it: its context wired afresh for
 * each answer (a tab's swapped in, a page more, a read afresh), so a tree
 * never draws with the wiring of the one before it; the `Bar` at its top
 * lifted out (`lift`), for the screen's top bar to hold.
 */
@Composable
fun rememberShown(level: Level, shell: Shell, wiring: Wiring, lift: Boolean = true): Shown {
    val accounts = shell.accounts
    return remember(level, level.answers, accounts) {
        level.context.wire(level, shell, wiring)
        val drawn = level.drawn
        val ui = (drawn as? Drawn.Tree)?.ui
        val lifted = if (lift) ui?.get("root")?.let(::liftBar) else null
        val body = if (ui != null && lifted != null) Drawn.Tree(ui.with("root", lifted.first)) else drawn
        Shown(drawn, body, lifted?.second)
    }.also {
        // A tab's call slow to come: the page list a skeleton, the rest as it is.
        level.context.pending = level.slow && level.swapping
    }
}

/**
 * One level's screen, as the iOS app's: its call's answer drawn by HUD's
 * kit under a top bar holding its title and its lifted `Bar`'s buttons, a
 * page more loaded as the foot of its list comes on screen, pulled down to
 * read it afresh; while it loads, its tree as last drawn, else its screen's
 * skeleton as last drawn. Each time it shows it is read afresh, a thin line
 * moving under the bar meanwhile, the answer drawn in place, where it was
 * scrolled; a read afresh that fails leaves what is drawn, saying so in a
 * small button that tries again. A call that needs an account says so,
 * with a way to sign in.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LevelScreen(level: Level, shell: Shell, wiring: Wiring, title: String?, large: Boolean, back: (() -> Unit)?) {
    val shown = rememberShown(level, shell, wiring)
    Column(Modifier.fillMaxSize().background(HudColors.tileSurface)) {
        TopAppBar(
            title = {
                if (title != null) {
                    Text(
                        title, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        style = TextStyle(fontFamily = GrainConfig.display, fontSize = if (large) 30.sp else 20.sp),
                    )
                }
            },
            navigationIcon = {
                if (back != null) {
                    IconButton(onClick = back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back") }
                }
            },
            actions = {
                val bar = shown.bar
                if (bar != null && !level.needsSignIn) {
                    CompositionLocalProvider(LocalViewContext provides level.context) {
                        Row(horizontalArrangement = Arrangement.spacedBy(Space.s3), verticalAlignment = Alignment.CenterVertically) { BarItems(bar) }
                    }
                    Spacer(Modifier.width(Space.s3))
                }
            },
            colors = TopAppBarDefaults.topAppBarColors(containerColor = HudColors.tileSurface, titleContentColor = HudColors.text),
        )
        LevelBody(level, shell, shown, Modifier.weight(1f))
    }
}

/** A level's body, under whatever heads it: read afresh as it shows, pulled down to read afresh, paged at its foot. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LevelBody(level: Level, shell: Shell, shown: Shown, modifier: Modifier = Modifier) {
    val scope = rememberCoroutineScope()
    var pulled by remember(level) { mutableStateOf(false) }
    // Read afresh each time it shows (the top of its stack again), a load kept going as it is covered.
    // In front only while it shows: a list's `shown` (notifications marked seen) waits under another.
    val showing = LocalShowing.current
    LaunchedEffect(level, showing) {
        level.context.active = showing
        if (!showing) return@LaunchedEffect
        val client = shell.client
        shell.scope.launch { level.load(client) }
    }
    // While it shows, a tree with `events` (a conversation, the inbox) is read again, in place, as the
    // app's event source answers an entry it fits, or a gap: the source asked as often as it says meanwhile.
    val events = level.drawn?.events
    val loop = shell.events
    LaunchedEffect(level, showing, events, loop) {
        if (!showing || events == null || loop == null) return@LaunchedEffect
        val client = shell.client
        val stop = loop.listen(events.on, events.everyMs) { shell.scope.launch { runCatching { level.reload(client) } } }
        try {
            awaitCancellation()
        } finally {
            stop()
        }
    }
    val retry: () -> Unit = {
        val client = shell.client
        shell.scope.launch { level.load(client) }
    }
    val pull = rememberPullToRefreshState()
    var touching by remember { mutableStateOf(false) }
    // Let go and not refreshing, the indicator goes back up out of sight, as
    // a pull's release takes it: should anything leave it part way down (a
    // release's slide up cut short), it would peek under the bar for good.
    LaunchedEffect(level, pull) {
        snapshotFlow { !pulled && !touching && !pull.isAnimating && pull.distanceFraction > 0f }
            .collect { if (it) pull.animateToHidden() }
    }
    Box(modifier.fillMaxSize().background(HudColors.tileSurface)) {
        PullToRefreshBox(
            isRefreshing = pulled,
            onRefresh = {
                level.told.clear()
                pulled = true
                scope.launch {
                    level.load(shell.client)
                    pulled = false
                }
            },
            modifier = Modifier
                .fillMaxSize()
                // Whether a finger is down, read before the pull sees it, consuming nothing.
                .pointerInput(Unit) {
                    awaitPointerEventScope {
                        while (true) touching = awaitPointerEvent(PointerEventPass.Initial).changes.any { it.pressed }
                    }
                },
            state = pull,
        ) {
            val body = shown.body
            val via = level.permission
            if (via != null) {
                // Refused for want of a permission: a set's, which its server grants shortly, Try again; one the app asks for itself, Sign in again.
                val screen = level.title ?: shell.config.tabs.getOrNull(shell.selected)?.label ?: shell.config.name
                when (via) {
                    PermissionVia.SET -> PermissionAsk(shell.config.name, screen, retry = { level.load(shell.client, retry = true) })
                    PermissionVia.DIRECT -> PermissionAsk(shell.config.name, screen, signInAgain = { shell.signInAgain(level) })
                }
            } else if (!level.needsSignIn && body != null && body.pagesItself) {
                ResultView(body, level.context, Modifier.fillMaxSize(), onRetry = retry)
            } else {
                // Where it was scrolled, kept with the level's saved state while it is on the stack.
                val list = rememberSaveable(level.id, saver = LazyListState.Saver) { LazyListState() }
                // What a re-tap of its tab reads, and scrolls to the top each time it asks.
                DisposableEffect(level, list) {
                    level.list = list
                    onDispose { if (level.list === list) level.list = null }
                }
                LaunchedEffect(level, list) {
                    snapshotFlow { level.toTop }.drop(1).collect { list.scrollToTop() }
                }
                val next = body?.nextPage
                // A page more as the foot of the list comes near: its last few items on screen.
                LaunchedEffect(level, next) {
                    if (next == null) return@LaunchedEffect
                    snapshotFlow {
                        // Only once the list is measured: before, it has no items on screen and no viewport.
                        list.layoutInfo.let { info ->
                            val last = info.visibleItemsInfo.lastOrNull()
                            val below = if (last == null) 0 else last.offset + last.size - info.viewportEndOffset
                            nearEnd(info.totalItemsCount, last?.index, below, info.viewportEndOffset - info.viewportStartOffset, PageAhead)
                        }
                    }.collect { near ->
                        if (near && !level.loadingMore && level.moreError == null && !level.swapping) {
                            level.loadMore(shell.client)
                        }
                    }
                }
                CompositionLocalProvider(LocalListBleed provides Space.s3) {
                    // Lazy: a long feed composes only the rows near the view.
                    LazyColumn(
                        Modifier.fillMaxSize(),
                        state = list,
                        contentPadding = PaddingValues(
                            start = Space.s3, end = Space.s3, bottom = Space.s2,
                            // A place's map first meets the bar, pinned or not, and its skeleton's while it loads: no padding over it.
                            top = if (!level.needsSignIn && leadsWithBleed(body, level, LocalStackRoot.current)) 0.dp else Space.s2,
                        ),
                    ) {
                        when {
                            level.needsSignIn -> item(key = "sign-in") { SignInAsk(shell, "Sign in to see this") }
                            body != null -> {
                                resultItems(body, level.context, onRetry = retry)
                                // No page more of a list on its way out.
                                if (!level.swapping && body.nextPage != null) {
                                    item(key = "foot", contentType = "foot") { Box(Modifier.padding(top = Space.s3)) { Foot(level, shell, body) } }
                                }
                            }
                            // Its screen as last drawn, shown once the load is slow.
                            else -> item(key = "skeleton") { SkeletonView(Skeleton.recall(level.call), delayed = true) }
                        }
                    }
                }
            }
        }
        // Over what is drawn, so marking it moves nothing.
        val error = level.refreshError
        if (level.refreshing && !pulled) {
            RefreshingLine(Modifier.align(Alignment.TopCenter))
        } else if (error != null && !level.refreshing) {
            RefreshFailed(error, retry, Modifier.align(Alignment.TopCenter))
        }
    }
}

/** Whether what is drawn, or the skeleton drawn while it loads, leads with what bleeds. */
private fun leadsWithBleed(body: Drawn?, level: Level, root: Boolean): Boolean =
    body?.leadsWithBleed(root) ?: Skeleton.leadsWithBleed(Skeleton.recall(level.call), root)

/**
 * Smoothly to the top: from far down, a jump to a screen or so from it
 * first, so the glide is short however far it was scrolled.
 */
private suspend fun LazyListState.scrollToTop() {
    val screen = layoutInfo.visibleItemsInfo.size.coerceAtLeast(1)
    if (firstVisibleItemIndex > screen) scrollToItem(screen)
    animateScrollToItem(0)
}

/** How many items from its end a list asks for a page more: its foot and a few rows. */
private const val PageAhead = 6

/** A list's foot: a spinner while a page more comes, or why it didn't with a way to try again; until one is asked for, its room, still, so nothing below the fold animates for ever. */
@Composable
private fun Foot(level: Level, shell: Shell, drawn: Drawn) {
    if (drawn.nextPage == null) return
    Box(Modifier.fillMaxWidth().padding(vertical = Space.s4), contentAlignment = Alignment.Center) {
        val error = level.moreError
        if (error != null) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Space.s2)) {
                Text(error, style = HudType.small, color = HudColors.muted, textAlign = TextAlign.Center)
                TextButton(onClick = { shell.scope.launch { level.loadMore(shell.client) } }) { Text("Try again") }
            }
        } else if (level.loadingMore) {
            CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp, color = HudColors.muted)
        } else {
            Spacer(Modifier.size(24.dp))
        }
    }
}

/** Asking to sign in, in place of what needs an account. */
@Composable
fun SignInAsk(shell: Shell, words: String) {
    Column(
        Modifier.fillMaxWidth().padding(top = Space.s5),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Space.s2),
    ) {
        Text(words, style = HudType.heading, color = HudColors.text, textAlign = TextAlign.Center)
        Text("This needs your account.", style = HudType.body, color = HudColors.muted, textAlign = TextAlign.Center)
        if (!shell.signedIn) {
            Spacer(Modifier.height(Space.s2))
            Button(onClick = { shell.askSignIn() }) { Text("Sign in") }
        }
    }
}

/** A level's tree being read afresh: a short stroke of the accent moving along a thin line under the bar, over what is drawn. */
@Composable
private fun RefreshingLine(modifier: Modifier) {
    val along by rememberInfiniteTransition(label = "refreshing").animateFloat(
        -0.25f, 1f, infiniteRepeatable(tween(900, easing = LinearEasing), RepeatMode.Restart), label = "along",
    )
    val accent = HudColors.accent
    BoxWithConstraints(modifier.fillMaxWidth().height(2.dp).semantics { contentDescription = "Refreshing" }) {
        Box(
            Modifier
                .offset(x = maxWidth * along)
                .width(maxWidth / 4)
                .height(2.dp)
                .background(accent, RoundedCornerShape(1.dp)),
        )
    }
}

/** A level's tree not read afresh: what is drawn stays, and a small button over its top says so and tries again. */
@Composable
private fun RefreshFailed(error: String, retry: () -> Unit, modifier: Modifier) {
    Surface(
        onClick = retry,
        modifier = modifier.padding(top = Space.s2).semantics { contentDescription = "Couldn't refresh: $error" },
        shape = RoundedCornerShape(50),
        color = HudColors.panel,
        contentColor = HudColors.muted,
        shadowElevation = 2.dp,
    ) {
        Row(Modifier.padding(horizontal = Space.s3, vertical = Space.s1), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Filled.Refresh, contentDescription = null, Modifier.size(14.dp))
            Spacer(Modifier.width(Space.s1))
            Text("Couldn't refresh", style = HudType.caption)
        }
    }
}

/**
 * Wire it for `level`'s result, as the iOS app wires its own: its trust,
 * where its taps go, how its screen closes after an action that leaves,
 * and what its feed is told. Writes need the account: a result made as none
 * draws no actions, no forms and no Sign out; each done is told (`wrote`);
 * after a procedure called, every badge is counted again, a moment later. A view's
 * Sign out (`{host: signOut}`) signs the shell out, and its `Accounts`
 * lists the accounts kept on the device; signed out, a form's Sign in to
 * comment asks the shell to sign in.
 */
fun ViewContext.wire(level: Level, shell: Shell, wiring: Wiring) {
    val ui = level.ui
    trusted = ui?.get("trusted").isTrue
    // An account a mention names opens in the app the tree is of, where it has a page (`ui.people`), else across its apps.
    val people = ui?.get("people").string
    onOpenActor = { actor ->
        wiring.open(if (people != null) Call("describe_app", json("domain" to people, "actor" to actor)) else Call("describe_repo", json("actor" to actor)))
    }
    onOpenLink = { shell.openLink(it) }
    onReplace = wiring.replace
    onLeave = wiring.leave
    onSheet = wiring.sheet
    // A call asked for in the tab's root's place (My feeds' feeds); in a sheet or the stories, as any.
    onRoot = wiring.root?.let { root -> { call, _ -> root(call) } }
    player = shell.player
    playerOrigin = level
    if (level.viewer == null) {
        onAction = null
        onTool = null
        onUpload = null
        onHost = null
        onSignIn = { shell.askSignIn() }
        accounts = null
    } else {
        onSignIn = null
        accounts = shell.hostAccounts
        onHost = { what -> if (what == Hosted.SignOut) shell.signOut() }
        onAction = { call ->
            val result = shell.client.call(call.tool)
            if (result.isError) throw HudError.Tool(result.text.ifEmpty { "The action failed." })
            wiring.wrote()
            // Notifications marked seen, a conversation read: the badges count afresh. A setting set: the scheme too, and Home's root.
            if (call is ActionCall.Procedure) {
                shell.badges.countSoon()
                if (call.method == shell.config.scheme?.after) shell.scope.launch { shell.refreshScheme() }
                shell.scope.launch { shell.rechoose(call.method) }
            }
            result.created
        }
        onTool = { call ->
            val result = shell.client.call(call)
            if (result.isError) throw HudError.Tool(result.text.ifEmpty { "HUD couldn't do that." })
            if (call.name in LastTree.writes) wiring.wrote()
            result.structuredContent ?: EmptyObject
        }
        val client = shell.client
        onUpload = { bytes, progress -> client.uploadBlob(bytes, progress = progress) }
    }
    onMore = {
        level.loadMore(shell.client)
        level.moreError?.let { throw HudError.Tool(it) }
    }
    onReload = { shell.reload(level) }
    // A list that pages itself (a profile's panes, Explore's recent galleries), signed in or not.
    onListMore = { call -> Drawn.of(shell.client.call(call)).listPage() }
    wireReport(ui?.get("report"), level, shell, wiring)
}

/** What a tree's feed is told (`ui.report`, `{feed, seen}`), where `seen` says it may be: each item's `report` as it comes on screen, as it is opened, and with the event of an interaction it asks for. */
private fun ViewContext.wireReport(report: JsonElement?, level: Level, shell: Shell, wiring: Wiring) {
    val feed = report["feed"].string
    val pages = wiring.pages
    if (feed == null || !report["seen"].isTrue) {
        onCall = { call, _ -> wiring.open(call) }
        onPages = pages?.let { go -> { found, _ -> go(found) } }
        onSeen = null
        onInteraction = null
        return
    }
    val opened = { item: JsonElement? ->
        if (item != null) shell.feedback.add(feed, item.merged(json("event" to Interactions.CLICKTHROUGH)))
    }
    onCall = { call, item ->
        opened(item)
        wiring.open(call)
    }
    onPages = pages?.let { go ->
        { found, item ->
            opened(item)
            go(found)
        }
    }
    onSeen = { item ->
        val uri = item["item"].string
        if (uri != null && level.told.add(uri)) shell.feedback.add(feed, item.merged(json("event" to Interactions.SEEN)))
    }
    onInteraction = { event, item -> shell.feedback.now(feed, item.merged(json("event" to event))) }
}
