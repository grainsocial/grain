package social.grain

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Home
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.layout.layout
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import place.hud.kit.support.HudColors
import place.hud.kit.support.HudThemed
import place.hud.kit.tree.LocalStackRoot

/**
 * The app: in the scheme the account chose (light or dark), else the
 * device's, in Grain's look and faces; the tabs drawn anew each time they
 * start afresh (another account), as the web loads its page anew. Below
 * the minimum version grain.social asks for, only "Update Grain".
 */
@Composable
fun GrainApp(shell: Shell, gate: UpdateGate) {
    val dark = shell.preferredDark ?: isSystemInDarkTheme()
    HudThemed(shell.config.theme(dark), GrainConfig.typefaces) {
        if (gate.blocked != null) {
            UpdateScreen(gate)
        } else {
            key(shell.starts) { ShellScreen(shell) }
        }
    }
}

/**
 * The tab bar, each tab its own stack; over them the stories, a sheet, and
 * signing in. Each tab with a `badge` (Notifications, Messages) shows how
 * many are new on it (`Badges`), counted at launch, as the app comes to the
 * front (`MainActivity`), and every minute: but one with `on` while the
 * app's event source answers, which counts it a moment after an entry it fits.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShellScreen(shell: Shell) {
    val saved = rememberSaveableStateHolder()
    LaunchedEffect(Unit) {
        while (true) {
            delay(60_000)
            shell.badges.minute(sourced = shell.events?.ok?.value == true)
        }
    }
    Box(Modifier.fillMaxSize().background(HudColors.tileSurface)) {
        Scaffold(
            bottomBar = { TabBar(shell) },
            containerColor = HudColors.tileSurface,
            contentWindowInsets = WindowInsets(0.dp),
        ) { padding ->
            Box(Modifier.padding(padding)) {
                val tab = shell.selected
                key(tab) { TabStack(shell, tab, saved) }
            }
        }
        BackHandler(enabled = shell.canGoBack && shell.stories == null && !shell.askingSignIn) { shell.back() }
        shell.stories?.let { stories -> key(stories) { StoryPager(stories, shell) } }
        if (shell.askingSignIn) SignInScreen(shell)
    }
    shell.sheet?.let { sheet -> key(sheet) { SheetScreen(shell, sheet) } }
}

/** The tabs along the foot, as web/grain.social.json names them, each its icon as the web draws it. */
@Composable
private fun TabBar(shell: Shell) {
    NavigationBar(containerColor = HudColors.tileSurface) {
        shell.config.tabs.forEachIndexed { i, tab ->
            NavigationBarItem(
                selected = i == shell.selected,
                onClick = { shell.choose(i) },
                icon = {
                    BadgedBox(badge = {
                        val n = shell.badges[i]
                        if (n > 0) Badge { Text(if (n > 99) "99+" else "$n") }
                    }) {
                        val glyph = tab.glyph
                        if (glyph != null) Icon(glyph, contentDescription = tab.label, Modifier.size(24.dp)) else Icon(Icons.Filled.Home, tab.label)
                    }
                },
                label = { Text(tab.label) },
                colors = NavigationBarItemDefaults.colors(
                    selectedIconColor = HudColors.accent,
                    selectedTextColor = HudColors.accent,
                    indicatorColor = HudColors.accentSoft,
                    unselectedIconColor = HudColors.muted,
                    unselectedTextColor = HudColors.muted,
                ),
            )
        }
    }
}

/**
 * One tab's stack: its root, titled by the tab (a wordmark, Home's "grain",
 * in the display face; one's own profile heads itself, untitled), and what
 * opened over it, each titled by its view's `Bar`, with a way back. Every
 * level on the stack stays composed, each with its saved state (where it
 * was scrolled), only the top laid out and drawn: going back shows the one
 * under it as it was, at once, with nothing to compose or measure afresh.
 * What opens slides in over the top, which slides a little away; going
 * back, the top slides off, kept until it is gone.
 */
@Composable
private fun TabStack(shell: Shell, tab: Int, saved: SaveableStateHolder) {
    val plan = shell.config.tabs[tab]
    val root = shell.roots[tab]
    val stack: List<Level?> = listOf(root) + shell.paths[tab]
    val top = stack.last()
    // Worked out as this composition sees the top change, so the slide starts this frame.
    val motion = remember { StackMotion(stack) }
    var progress by remember { mutableFloatStateOf(0f) }
    if (motion.step(stack)) progress = motion.from
    // Read so a slide's end, settled, draws afresh.
    var settled by remember { mutableIntStateOf(0) }
    settled.let { }
    val leaving = motion.leaving
    val under = motion.under
    LaunchedEffect(motion.slide) {
        val which = motion.slide
        try {
            if (motion.moving) animate(progress, motion.to, animationSpec = tween(StackSlide)) { value, _ -> progress = value }
        } finally {
            // Every level gone since the last slide settled, not only this one's: quick backs cut slides short.
            motion.settle(which)?.let { gone ->
                settled += 1
                for (level in gone) level?.let { saved.removeState(it.id) }
            }
        }
    }
    Box(Modifier.fillMaxSize().clipToBounds()) {
        for (level in stack + listOfNotNull(leaving?.takeIf { it !in stack })) {
            key(level?.id ?: "sign-in-$tab") {
                // Sliding in or off: the moving level, a fraction of the width from its place; the one under it a quarter as far the other way.
                val moving = if (leaving != null) leaving else if (under != null) top else null
                val shift: () -> Float = {
                    when {
                        moving == null -> 0f
                        level === moving -> progress
                        level === (leaving?.let { top } ?: under) -> -(1f - progress) / 4
                        else -> 0f
                    }
                }
                val shown = level === top || (moving != null && (level === leaving || level === under))
                Box(Modifier.stackLayer(shown, shift)) {
                    CompositionLocalProvider(LocalShowing provides (level === top)) {
                        saved.SaveableStateProvider(level?.id ?: "sign-in-$tab") {
                            when {
                                level == null -> SignInTab(shell, plan)
                                level === root -> LevelScreen(
                                    level, shell, Wiring.tab(shell, level, tab),
                                    title = if (plan.titled) plan.wordmark ?: plan.label else null, large = true, back = null,
                                )
                                // Pushed over the tab's root: no feeds strip, whose tabs swap the screen in place.
                                else -> CompositionLocalProvider(LocalStackRoot provides false) {
                                    LevelScreen(level, shell, Wiring.tab(shell, level, tab), title = level.title, large = false, back = { shell.back() })
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** How long a level takes to slide on or off its tab's stack, in ms. */
private const val StackSlide = 300

/**
 * A level on its tab's stack: laid out and drawn, `shift()` of its width
 * along, while `shown`; else neither measured nor drawn, though it stays
 * composed, its state kept.
 */
private fun Modifier.stackLayer(shown: Boolean, shift: () -> Float): Modifier = layout { measurable, constraints ->
    if (!shown) {
        layout(constraints.minWidth, constraints.minHeight) {}
    } else {
        val placeable = measurable.measure(constraints)
        layout(placeable.width, placeable.height) {
            placeable.placeWithLayer(0, 0) { translationX = shift() * placeable.width }
        }
    }
}

/** Whether a level's screen is the top of its tab's stack, shown: one under it, kept composed, is not. */
val LocalShowing = compositionLocalOf { true }

/** A tab that needs an account, signed out. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SignInTab(shell: Shell, plan: GrainConfig.Tab) {
    Column(Modifier.fillMaxSize().background(HudColors.tileSurface)) {
        TopAppBar(
            title = { Text(plan.label, style = TextStyle(fontFamily = GrainConfig.display, fontSize = 30.sp)) },
            colors = TopAppBarDefaults.topAppBarColors(containerColor = HudColors.tileSurface, titleContentColor = HudColors.text),
        )
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())) {
            SignInAsk(shell, "Sign in to see your ${plan.label.lowercase()}")
        }
    }
}

/**
 * A call shown as a sheet over what is open, as Grain's story comments:
 * full height, in the app's look (over the stories, dark); what opens from
 * it opens on the tab.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SheetScreen(shell: Shell, sheet: SheetLevel) {
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val theme = if (sheet.overStories) shell.config.dark else shell.config.theme(shell.preferredDark ?: isSystemInDarkTheme())
    HudThemed(theme, GrainConfig.typefaces) {
        ModalBottomSheet(
            onDismissRequest = { shell.sheet = null },
            sheetState = state,
            containerColor = HudColors.tileSurface,
        ) {
            // Over a tab, not a tab's root: no feeds strip, whose tabs swap the screen in place.
            CompositionLocalProvider(LocalStackRoot provides false) {
                val level = sheet.level
                val shown = rememberShown(level, shell, Wiring.sheet(shell, level, sheet.tab))
                Column(Modifier.fillMaxSize()) {
                    level.title?.let { title ->
                        Text(
                            title, style = TextStyle(fontFamily = GrainConfig.display, fontSize = 18.sp), color = HudColors.text,
                            modifier = Modifier.padding(start = 16.dp, bottom = 8.dp),
                        )
                    }
                    LevelBody(level, shell, shown, Modifier.weight(1f))
                }
            }
        }
    }
}
