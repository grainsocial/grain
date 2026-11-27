package social.grain

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import place.hud.kit.data.Skeleton
import place.hud.kit.support.HudThemed
import place.hud.kit.support.Space
import place.hud.kit.tree.LocalSlidesTrailing
import place.hud.kit.tree.OpenedForm
import place.hud.kit.view.ResultView
import place.hud.kit.view.SkeletonView
import place.hud.kit.view.Way
import kotlin.math.abs
import kotlin.math.min

/** The room the ✕ takes at the end of the slides' top row. */
private val Close = 44.dp

/**
 * The stories over the tabs, full screen on black, paged as grain-ios pages
 * people's stories: the page in front with its neighbours either side read
 * and drawn ahead, inactive. Swiped sideways, the page shrinks and fades as
 * the neighbour that way comes in. Its `Slides` running off an end goes on
 * the same way: past the last page, the stories close. Dragged down, it
 * follows and shrinks a little, and past a third of the height it closes.
 * Taps and holds go to the page's `Slides`. Drawn dark, whatever the
 * scheme. Your story with none (`Stories.alone`): its form alone over the
 * tabs, nothing drawn meanwhile; it closing, sent or not, closes the
 * stories.
 */
@Composable
fun StoryPager(stories: Stories, shell: Shell) {
    BackHandler { shell.closeStories() }
    if (stories.alone) {
        HudThemed(shell.config.dark, GrainConfig.typefaces) {
            StoryPage(stories, stories.first, shell, active = true, end = {}, alone = { shell.closeStories() })
        }
        return
    }
    val pager = rememberPagerState(initialPage = stories.first) { stories.levels.size }
    val scope = rememberCoroutineScope()
    val dy = remember { Animatable(0f) }
    val density = LocalDensity.current
    LaunchedEffect(pager) { snapshotFlow { pager.currentPage }.collect(stories::moved) }
    HudThemed(shell.config.dark, GrainConfig.typefaces) {
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val height = with(density) { maxHeight.toPx() }
            val down = min(dy.value / with(density) { 300.dp.toPx() }, 1f)
            Box(
                Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 1 - down))
                    .pointerInput(stories) {
                        detectVerticalDragGestures(
                            onDragEnd = {
                                scope.launch {
                                    if (dy.value > height * 0.35f) {
                                        dy.animateTo(height + 100f)
                                        shell.closeStories()
                                    } else {
                                        dy.animateTo(0f)
                                    }
                                }
                            },
                            onDragCancel = { scope.launch { dy.animateTo(0f) } },
                            onVerticalDrag = { change, amount ->
                                change.consume()
                                scope.launch { dy.snapTo((dy.value + amount).coerceAtLeast(0f)) }
                            },
                        )
                    },
            ) {
                // The slides' top row ends before the ✕, their ⋯ just before it.
                CompositionLocalProvider(LocalSlidesTrailing provides Close - Space.s3) {
                    HorizontalPager(
                        state = pager,
                        beyondViewportPageCount = 1,
                        modifier = Modifier.fillMaxSize().graphicsLayer {
                            translationY = dy.value
                            scaleX = 1 - down * 0.1f
                            scaleY = 1 - down * 0.1f
                        },
                    ) { i ->
                        val away = abs(pager.currentPage - i + pager.currentPageOffsetFraction).coerceAtMost(1f)
                        Box(
                            Modifier.fillMaxSize().graphicsLayer {
                                val scale = 1 - away * 0.08f
                                scaleX = scale
                                scaleY = scale
                                alpha = 1 - away
                            },
                        ) {
                            StoryPage(
                                stories, i, shell,
                                active = i == pager.currentPage && !pager.isScrollInProgress,
                                end = { way ->
                                    if (i != pager.currentPage || pager.isScrollInProgress) return@StoryPage
                                    when (way) {
                                        Way.Next -> if (i + 1 < stories.levels.size) scope.launch { pager.animateScrollToPage(i + 1) } else shell.closeStories()
                                        Way.Previous -> if (i > 0) scope.launch { pager.animateScrollToPage(i - 1) }
                                    }
                                },
                            )
                        }
                    }
                }
                IconButton(
                    onClick = { shell.closeStories() },
                    modifier = Modifier.align(Alignment.TopEnd).statusBarsPadding().padding(top = Space.s1).size(Close),
                ) {
                    Icon(Icons.Filled.Close, contentDescription = "Close", tint = Color.White)
                }
            }
        }
    }
}

/**
 * One page of the stories: its call's answer drawn by HUD's kit with its
 * level's context, in front or drawn ahead (`active`), held while a sheet
 * is up over it. What opens from it closes the stories and opens on the
 * tab; a story deleted (an action that leaves) closes them. With `alone`,
 * only the form its call opens at (`OpenedForm`), once it answers afresh,
 * nothing before, `alone` told as it closes.
 */
@Composable
private fun StoryPage(stories: Stories, i: Int, shell: Shell, active: Boolean, end: (Way) -> Unit, alone: (() -> Unit)? = null) {
    val level = stories.levels[i]
    val tab = stories.tab
    val wiring = remember(level) {
        Wiring(
            open = { call ->
                shell.closeStories()
                shell.open(call, tab)
            },
            replace = { shell.replace(level, it) },
            pages = null,
            // Its comments as a sheet over it, the story held meanwhile.
            sheet = { shell.openSheet(it, tab) },
            leave = { shell.closeStories() },
            wrote = { shell.wrote(level, tab) },
        )
    }
    val shown = rememberShown(level, shell, wiring, lift = false)
    val held = shell.sheet != null
    SideEffect {
        level.context.onEnd = end
        level.context.active = active
        level.context.held = held
    }
    LaunchedEffect(level) {
        if (level.drawn == null) {
            val client = shell.client
            shell.scope.launch { level.load(client) }
        }
    }
    if (alone != null) {
        val body = shown.body
        if (body != null && !level.refreshing && !level.swapping) OpenedForm(body, level.context, alone)
        return
    }
    Box(Modifier.fillMaxSize().systemBarsPadding()) {
        val body = shown.body
        when {
            level.needsSignIn -> SignInAsk(shell, "Sign in to see this")
            body != null -> ResultView(body, level.context, Modifier.fillMaxSize(), onRetry = {
                val client = shell.client
                shell.scope.launch { level.load(client) }
            })
            // A story never seen here loads as a story would draw: HUD's story skeleton.
            else -> SkeletonView(Skeleton.recall(level.call, otherwise = Skeleton.slides), delayed = true)
        }
    }
}
