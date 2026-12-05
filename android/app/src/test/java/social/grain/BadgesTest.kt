package social.grain

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonElement
import org.junit.Assert.assertEquals
import org.junit.Test
import place.hud.kit.data.Call
import place.hud.kit.data.EventLoop
import place.hud.kit.data.EventSource
import place.hud.kit.data.HudJson
import place.hud.kit.data.json

// The tabs' badges, as the web shell counts them: each its call's count,
// none on the tab on show; a badge with `on` counted again a moment after
// an entry of the app's event source (the account's log, social.grain.getLog)
// it fits, by its $type as the app file matches them (Notifications' the
// notification entries, Messages' the chat ones), every one on a gap, and
// left out of the minute's counts while the source answers.

@OptIn(ExperimentalCoroutinesApi::class)
class BadgesTest {
    private val notifications = Call("query", json("method" to "social.grain.notification.getUnreadCount"))
    private val messages = Call("query", json("method" to "social.grain.chat.getUnreadCount"))
    private val other = Call("query", json("method" to "other.getUnreadCount"))
    private val getLog = Call("query", json("method" to "social.grain.getLog"))
    private val notification = "social.grain.notification.defs#logNotification"
    private val seen = "social.grain.notification.defs#logNotificationsSeen"
    private val message = "social.grain.chat.defs#logMessage"
    private val read = "social.grain.chat.defs#logRead"
    private val tabs = listOf(
        tab("Home", null),
        tab("Notifications", GrainConfig.Badge(notifications, "count", types(notification, seen))),
        tab("Messages", GrainConfig.Badge(messages, "count", types(message, read))),
        // A badge the source does not count again: its minute timer alone.
        tab("Other", GrainConfig.Badge(other, "count")),
    )

    private fun types(vararg types: String) = types.map { HudJson.parseToJsonElement("""{"${'$'}type":"$it"}""") }

    private fun tab(label: String, badge: GrainConfig.Badge?) =
        GrainConfig.Tab(label, "", null, Call("query", json("method" to label)), null, null, null, badge)

    private fun answer(count: Int): JsonElement = HudJson.parseToJsonElement("""{"response":{"count":$count}}""")

    /** A loop over the given answers of the log, each `{cursor, logs, gap?}`. */
    private fun loop(vararg answers: String): EventLoop {
        val left = ArrayDeque(answers.toList())
        return EventLoop(EventSource(getLog, "cursor", "logs", "gap"), { HudJson.parseToJsonElement("""{"response":${left.removeFirst()}}""") })
    }

    private fun entry(type: String) = """{"${'$'}type":"$type","convo":"c1"}"""

    @Test
    fun aBadgeIsItsCallsCountButNoneOnTheTabOnShow() = runTest {
        var shown = 0
        val asked = mutableListOf<Call>()
        val badges = Badges(tabs, backgroundScope, { shown }) { call ->
            asked += call
            answer(if (call == notifications) 3 else 2)
        }
        badges.countAll()
        runCurrent()
        assertEquals(listOf(notifications, messages, other), asked)
        assertEquals(0, badges[0])
        assertEquals(3, badges[1])
        assertEquals(2, badges[2])
        // Messages chosen: cleared, and counted as none while it shows.
        shown = 2
        badges.clear(2)
        assertEquals(0, badges[2])
        badges.count(2)
        assertEquals(0, badges[2])
    }

    @Test
    fun anEntryCountsTheBadgeItsTypeFitsAgainAMomentLaterOnceForABurst() = runTest {
        val asked = mutableListOf<Call>()
        val badges = Badges(tabs, backgroundScope, { 0 }) { call ->
            asked += call
            answer(1)
        }
        val loop = loop(
            """{"cursor":"a","logs":[]}""",
            """{"cursor":"b","logs":[${entry(message)}]}""",
            """{"cursor":"c","logs":[${entry(read)}]}""",
            """{"cursor":"d","logs":[${entry(notification)}]}""",
        )
        badges.listen(loop)
        // The first answer only gives the cursor; the next two, a chat entry each: Messages counted once.
        loop.poll()
        loop.poll()
        loop.poll()
        runCurrent()
        assertEquals(emptyList<Call>(), asked)
        advanceTimeBy(Badges.SOON_MS + 1)
        assertEquals(listOf(messages), asked)
        assertEquals(1, badges[2])
        assertEquals(0, badges[1])
        // A notification: Notifications alone.
        loop.poll()
        advanceTimeBy(Badges.SOON_MS + 1)
        assertEquals(listOf(messages, notifications), asked)
        assertEquals(1, badges[1])
    }

    @Test
    fun aGapCountsEveryBadgeWithOnAgain() = runTest {
        val asked = mutableListOf<Call>()
        val badges = Badges(tabs, backgroundScope, { 0 }) { call ->
            asked += call
            answer(1)
        }
        val loop = loop("""{"cursor":"a","logs":[]}""", """{"cursor":"b","logs":[],"gap":true}""")
        badges.listen(loop)
        loop.poll()
        loop.poll()
        advanceTimeBy(Badges.SOON_MS + 1)
        assertEquals(setOf(notifications, messages), asked.toSet())
        assertEquals(2, asked.size)
    }

    @Test
    fun theMinutesCountsLeaveABadgeWithOnToTheSourceWhileItAnswers() = runTest {
        val asked = mutableListOf<Call>()
        val badges = Badges(tabs, backgroundScope, { 0 }) { call ->
            asked += call
            answer(1)
        }
        badges.minute(sourced = true)
        runCurrent()
        assertEquals(listOf(other), asked)
        badges.minute(sourced = false)
        runCurrent()
        assertEquals(listOf(other, notifications, messages, other), asked)
    }

    @Test
    fun oneCountOfATabAtATimeAndOneAskedMeanwhileMadeAfter() = runTest {
        val answers = ArrayDeque(listOf(CompletableDeferred<JsonElement>(), CompletableDeferred()))
        var asked = 0
        val badges = Badges(tabs, backgroundScope, { 0 }) { _ ->
            asked += 1
            answers[asked - 1].await()
        }
        launch { badges.count(1) }
        launch { badges.count(1) }
        launch { badges.count(1) }
        runCurrent()
        assertEquals(1, asked)
        answers[0].complete(answer(4))
        runCurrent()
        // The two asked meanwhile, made once, after.
        assertEquals(2, asked)
        answers[1].complete(answer(5))
        runCurrent()
        assertEquals(5, badges[1])
    }
}
