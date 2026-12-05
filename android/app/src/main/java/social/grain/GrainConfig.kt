package social.grain

import android.content.Context
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import kotlinx.serialization.json.JsonElement
import place.hud.kit.data.Call
import place.hud.kit.data.EventSource
import place.hud.kit.data.HudJson
import place.hud.kit.data.PushPlan
import place.hud.kit.data.Route
import place.hud.kit.data.SignInPlan
import place.hud.kit.data.TabFirst
import place.hud.kit.data.arr
import place.hud.kit.data.get
import place.hud.kit.data.items
import place.hud.kit.data.obj
import place.hud.kit.data.str
import place.hud.kit.data.string
import place.hud.kit.support.Glyphs
import place.hud.kit.support.Typefaces
import place.hud.kit.workspace.Palette
import place.hud.kit.workspace.Theme

/**
 * The app as web/grain.social.json says it is, as the web shell and the iOS
 * app read it: its name, its tabs, each a tool call drawn as the root of its
 * own stack, and its look, a palette for light and one for dark. Signed out,
 * a tab draws its `guest` call instead: another call, or "call" for the same
 * one; a tab without one asks to sign in. Signed in, a tab with `first`
 * draws the root the account's data chooses (Home, the first feed pinned:
 * `Shell.chosenRoot`).
 */
class GrainConfig(json: JsonElement) {
    data class Tab(
        val label: String,
        val icon: String,
        /** The word its root screen is titled with, drawn as the app's logo, in place of `label`. */
        val wordmark: String?,
        val call: Call,
        /** The call signed out; null where it needs an account. */
        val guest: Call?,
        /** Its URL path at its root, where it has one of its own (Home's `/`). */
        val path: String?,
        /** Where its root is chosen from the account's data, signed in. */
        val first: TabFirst?,
        /** How many are new on it, signed in (Notifications' and Messages' unread counts). */
        val badge: Badge?,
    ) {
        /** The call it draws, signed in or not, before `first` chooses; null where it needs an account. */
        fun root(signedIn: Boolean): Call? = if (signedIn) call else guest

        /**
         * Whether its root screen has a title: not one's own profile (an
         * app's view of an actor, `describe_app`), which heads itself with
         * its avatar and name.
         */
        val titled: Boolean get() = call.name != "describe_app"

        /** Its icon, as the web draws it (HUD's glyphs: feed, compass, notification, people). */
        val glyph: ImageVector? get() = Glyphs.vector(icon)
    }

    /**
     * A tab's count: a call, the path to the number in its answer (in a
     * query's `response`), and the entries of the app's event source that
     * have it counted again ([on]); null for one counted each minute alone.
     */
    data class Badge(val call: Call, val count: String, val on: List<JsonElement>? = null)
    /** Where the account chose light or dark, signed in: a call, the path to the choice in its answer, and the procedure after which it is asked again. */
    data class Scheme(val call: Call, val at: String, val after: String?)

    /** What a row of the accounts shows (`frame.account.picture`): the call each account's own profile is read with, and its picture's, name's and handle's paths in the answer. */
    data class AccountPicture(val call: Call, val at: String?, val name: String?, val handle: String?)

    val domain: String = json.str("domain") ?: "grain.social"
    val name: String = json.str("name") ?: domain
    val tabs: List<Tab> = json.items("tabs").mapNotNull { tab ->
        val label = tab.str("label") ?: return@mapNotNull null
        val call = call(tab["call"]) ?: return@mapNotNull null
        val guest = if (tab["guest"].string == "call") call else call(tab["guest"])
        val badge = call(tab["badge"]["call"])?.let { Badge(it, tab["badge"].str("count") ?: "count", tab["badge"]["on"].arr) }
        Tab(label, tab.str("icon") ?: "", tab.str("wordmark"), call, guest, tab.str("path"), TabFirst.of(tab["first"]), badge)
    }
    /** What changed in the account's data, asked in one loop while the app is in front: its screens and badges read again by it (HUD's docs/views.md, "Event sources"). */
    val events: EventSource? = EventSource.of(json["events"])
    val light: Theme? = theme(json["look"]["light"], dark = false)
    val dark: Theme? = theme(json["look"]["dark"], dark = true)
    val scheme: Scheme? = call(json["scheme"]["call"])?.let { call ->
        json["scheme"].str("at")?.let { Scheme(call, it, json["scheme"].str("after")) }
    }
    /** Its screens as URL paths: what a tapped notification or a grain.social link opens. */
    val routes: List<Route> = Route.all(json)
    val push: PushPlan? = PushPlan.of(json["push"])
    val signIn: SignInPlan? = SignInPlan.of(json)
    val accountPicture: AccountPicture? = json["frame"]["account"]["picture"].let { picture ->
        call(picture["call"])?.let { AccountPicture(it, picture.str("at"), picture.str("name"), picture.str("handle")) }
    }

    /** The wordmark Home is titled with, else the app's name. */
    val wordmark: String get() = tabs.firstNotNullOfOrNull { it.wordmark } ?: name

    /** The theme for a scheme. */
    fun theme(dark: Boolean): Theme? = if (dark) this.dark ?: light else light ?: this.dark

    private fun theme(palette: JsonElement?, dark: Boolean): Theme? {
        val colors = palette.obj ?: return null
        val scheme = if (dark) "dark" else "light"
        return Theme(key = "grain-$scheme", uri = null, creator = null, name = name, dark = dark, palette = Palette(colors))
    }

    companion object {
        /** The one bundled with the app, in its assets. */
        fun bundled(context: Context): GrainConfig =
            GrainConfig(HudJson.parseToJsonElement(context.assets.open("grain.social.json").bufferedReader().use { it.readText() }))

        /** A `{name, args}`. */
        private fun call(json: JsonElement?): Call? = Call.of(json)

        /**
         * Grain's faces, as the web shell sets its (`look.fonts`): Plus
         * Jakarta Sans for text, Syne at weight 800 for titles, both
         * Google Fonts' variable TTFs (OFL), as ios/Grain/Fonts has them.
         */
        val typefaces: Typefaces by lazy {
            fun sans(weight: Int) = Font(
                R.font.plus_jakarta_sans, FontWeight(weight),
                variationSettings = FontVariation.Settings(FontVariation.weight(weight)),
            )
            Typefaces(
                body = FontFamily(sans(400), sans(500), sans(600), sans(700)),
                display = display,
            )
        }

        /** Syne ExtraBold: the variable Syne at weight 800. */
        val display: FontFamily by lazy {
            FontFamily(Font(R.font.syne, FontWeight.ExtraBold, variationSettings = FontVariation.Settings(FontVariation.weight(800))))
        }
    }
}
