package social.grain

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil3.compose.AsyncImage
import kotlinx.coroutines.delay
import place.hud.kit.data.FoundActor
import place.hud.kit.data.SignInPlan

/**
 * Signing in, as grain-android's and the iOS app's sign-in, from what the
 * app file's `signIn` says (HUD's `SignInPlan`): over Grain's photo,
 * darkened, its wordmark, the plan's heading and line, the handle field
 * with the accounts its typeahead finds for what is typed (200 ms after
 * typing stops; a tap picks one and signs in), Sign in, Create one where
 * the plan offers it, and its legal line, whose links open in a Custom Tab.
 * Signing in goes through the HUD server's OAuth in a Custom Tab; what went
 * wrong shows in red. Without a plan: "Sign in to Grain", and no
 * suggestions.
 */
@Composable
fun SignInScreen(shell: Shell) {
    val plan = shell.config.signIn ?: SignInPlan(title = "Sign in to ${shell.config.name}", site = "https://${shell.config.domain}")
    var handle by remember { mutableStateOf("") }
    var picked by remember { mutableStateOf<String?>(null) }
    var suggestions by remember { mutableStateOf<List<FoundActor>>(emptyList()) }
    var searching by remember { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val name = handle.trim()
    val ready = name.isNotEmpty() && !shell.signingIn

    BackHandler { shell.askingSignIn = false }
    LaunchedEffect(Unit) { focus.requestFocus() }
    // Asks the typeahead 200 ms after typing stops; a lookup overtaken by more typing is let go.
    LaunchedEffect(handle) {
        val typeahead = plan.typeahead
        if (typeahead == null || handle == picked || typeahead.request(handle) == null) {
            searching = false
            suggestions = emptyList()
            return@LaunchedEffect
        }
        searching = true
        delay(200)
        suggestions = typeahead.search(handle)
        searching = false
    }

    fun go() {
        if (!ready) return
        keyboard?.hide()
        suggestions = emptyList()
        shell.signIn(name)
    }

    val links = remember(shell) { object : UriHandler { override fun openUri(uri: String) = shell.browse(uri) } }
    CompositionLocalProvider(LocalUriHandler provides links) {
        Box(Modifier.fillMaxSize().background(Color.Black).clickable(enabled = false) {}) {
            Image(
                painterResource(R.drawable.login_bg), contentDescription = null,
                modifier = Modifier.fillMaxSize(), contentScale = ContentScale.Crop,
            )
            Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.4f)))
            Column(
                Modifier.fillMaxSize().systemBarsPadding().imePadding().verticalScroll(rememberScrollState()),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Row(Modifier.fillMaxWidth()) {
                    TextButton(onClick = { shell.askingSignIn = false }) { Text("Cancel", color = Color.White) }
                }
                Spacer(Modifier.height(if (suggestions.isEmpty()) 40.dp else 12.dp))
                Column(Modifier.widthIn(max = 480.dp).padding(horizontal = 24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(shell.config.wordmark, style = TextStyle(fontFamily = GrainConfig.display, fontSize = 44.sp), color = Color.White)
                    Spacer(Modifier.height(if (suggestions.isEmpty()) 48.dp else 20.dp))
                    if (suggestions.isEmpty()) {
                        Text(plan.title, color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                        plan.text?.let {
                            Spacer(Modifier.height(6.dp))
                            Text(plan.linked(it), style = TextStyle(color = Color.White.copy(alpha = 0.7f), fontSize = 13.sp, textAlign = TextAlign.Center))
                        }
                        Spacer(Modifier.height(24.dp))
                    }
                    Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                        HandleField(handle, plan.placeholder ?: "alice.bsky.social", searching, focus, onChange = { handle = it }, onGo = { go() })
                        if (suggestions.isNotEmpty()) {
                            Suggestions(suggestions) { actor ->
                                picked = actor.handle
                                handle = actor.handle
                                keyboard?.hide()
                                suggestions = emptyList()
                                shell.signIn(actor.handle)
                            }
                        }
                        WhiteButton(if (shell.signingIn) null else "Sign in", enabled = ready, dim = name.isEmpty(), onClick = { go() })
                        plan.create?.let { create ->
                            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                create.text?.let { Text(it, color = Color.White.copy(alpha = 0.6f), fontSize = 13.sp) }
                                GlassButton(create.label, enabled = !shell.signingIn) {
                                    keyboard?.hide()
                                    shell.signIn(create = true)
                                }
                            }
                        }
                        plan.legal?.let {
                            Text(plan.linked(it), style = TextStyle(color = Color.White.copy(alpha = 0.5f), fontSize = 11.sp, textAlign = TextAlign.Center))
                        }
                    }
                    shell.signInError?.let {
                        Spacer(Modifier.height(16.dp))
                        Text(it, color = Color(0xFFFF6B6B), fontSize = 12.sp, textAlign = TextAlign.Center)
                    }
                    Spacer(Modifier.height(40.dp))
                }
            }
        }
    }
}

/** The handle field: an @, what is typed, and a spinner while the typeahead looks. */
@Composable
private fun HandleField(value: String, placeholder: String, searching: Boolean, focus: FocusRequester, onChange: (String) -> Unit, onGo: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier
            .fillMaxWidth()
            .background(Color.White.copy(alpha = 0.15f), shape)
            .border(1.dp, Color.White.copy(alpha = 0.25f), shape)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("@", color = Color.White.copy(alpha = 0.5f), fontWeight = FontWeight.Medium)
        Spacer(Modifier.size(10.dp))
        Box(Modifier.weight(1f)) {
            if (value.isEmpty()) Text(placeholder, color = Color.White.copy(alpha = 0.5f))
            BasicTextField(
                value, onChange,
                modifier = Modifier.fillMaxWidth().focusRequester(focus).semantics { contentDescription = "Your handle" },
                singleLine = true,
                textStyle = TextStyle(color = Color.White, fontSize = 16.sp),
                cursorBrush = SolidColor(Color.White),
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false,
                    keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go,
                ),
                keyboardActions = KeyboardActions(onGo = { onGo() }),
            )
        }
        if (searching) CircularProgressIndicator(Modifier.size(16.dp), color = Color.White.copy(alpha = 0.7f), strokeWidth = 2.dp)
    }
}

/** The accounts the typeahead found: each its face, name and handle; a tap picks it and signs in. */
@Composable
private fun Suggestions(found: List<FoundActor>, pick: (FoundActor) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .background(Color.White.copy(alpha = 0.1f), shape)
            .border(1.dp, Color.White.copy(alpha = 0.2f), shape)
            .padding(vertical = 4.dp),
    ) {
        found.forEachIndexed { i, actor ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .clickable { pick(actor) }
                    .padding(horizontal = 16.dp, vertical = 8.dp)
                    .semantics(mergeDescendants = true) {
                        contentDescription = actor.displayName?.let { "$it, @${actor.handle}" } ?: "@${actor.handle}"
                    },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                var failed by remember(actor) { mutableStateOf(false) }
                Box(Modifier.size(32.dp).clip(CircleShape).background(Color.White.copy(alpha = 0.4f))) {
                    val picture = if (failed) actor.avatarFallback else actor.avatar ?: actor.avatarFallback
                    if (picture != null) {
                        AsyncImage(
                            picture, contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize(),
                            onError = { if (!failed && actor.avatar != null) failed = true },
                        )
                    }
                }
                Spacer(Modifier.size(10.dp))
                Column(Modifier.weight(1f)) {
                    actor.displayName?.let {
                        Text(it, color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    Text("@${actor.handle}", color = Color.White.copy(alpha = 0.6f), fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            if (i < found.lastIndex) HorizontalDivider(Modifier.padding(start = 58.dp), color = Color.White.copy(alpha = 0.15f))
        }
    }
}

/** Sign in: white, its word black, or a spinner while signing in (`label` null). */
@Composable
private fun WhiteButton(label: String?, enabled: Boolean, dim: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .alpha(if (dim) 0.4f else 1f)
            .clip(RoundedCornerShape(12.dp))
            .background(Color.White)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        if (label == null) {
            CircularProgressIndicator(Modifier.size(20.dp), color = Color.Black, strokeWidth = 2.dp)
        } else {
            Text(label, color = Color.Black, fontWeight = FontWeight.SemiBold)
        }
    }
}

/** Create one: glass over the photo. */
@Composable
private fun GlassButton(label: String, enabled: Boolean, onClick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Box(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(Color.White.copy(alpha = 0.15f))
            .border(1.dp, Color.White.copy(alpha = 0.25f), shape)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = Color.White, fontWeight = FontWeight.SemiBold)
    }
}
