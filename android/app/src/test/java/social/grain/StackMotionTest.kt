package social.grain

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

// A tab's stack moving: a slide worked out as the stack changes, the level
// gone back from kept until its slide settles; and a list asking its next
// page only once measured and near its end.

class StackMotionTest {
    private val home = "home"
    private val profile = "profile"

    @Test
    fun goingBackKeepsTheLevelLeftUntilItsSlideSettles() {
        val motion = StackMotion(listOf(home, profile))
        assertTrue(motion.step(listOf(home)))
        // At once, as the stack changes: the profile slides off over Home, from where it was.
        assertSame(profile, motion.leaving)
        assertEquals(0f, motion.from)
        assertEquals(1f, motion.to)
        val which = motion.slide
        assertFalse(motion.step(listOf(home)))
        assertSame(profile, motion.leaving)
        assertEquals(listOf(profile), motion.settle(which))
        assertNull(motion.leaving)
    }

    @Test
    fun aPushSlidesInOverTheTopAndALaterSlideOutlivesAnEarlier() {
        val motion = StackMotion(listOf(home))
        motion.step(listOf(home, profile))
        assertSame(home, motion.under)
        assertEquals(1f, motion.from)
        val push = motion.slide
        // Back before the push settles: the back's slide stands.
        motion.step(listOf(home))
        assertNull(motion.settle(push))
        assertSame(profile, motion.leaving)
    }

    @Test
    fun quickBacksDropEveryLevelLeftOnceTheLastSlideSettles() {
        val gallery = "gallery"
        val motion = StackMotion(listOf(home, profile, gallery))
        motion.step(listOf(home, profile))
        val first = motion.slide
        motion.step(listOf(home))
        // The first back cut short: nothing goes yet, the profile still drawn sliding off.
        assertNull(motion.settle(first))
        assertEquals(listOf(gallery, profile), motion.settle(motion.slide))
        // Each once.
        motion.step(listOf(home, profile))
        assertEquals(emptyList<String>(), motion.settle(motion.slide))
    }

    @Test
    fun aLevelSwappedInPlaceDoesNotSlide() {
        val motion = StackMotion(listOf(home))
        assertTrue(motion.step(listOf("camera")))
        assertFalse(motion.moving)
    }

    @Test
    fun aListAsksItsNextPageOnceMeasuredAndNearItsEnd() {
        // Not yet measured: no items on screen, no viewport.
        assertFalse(nearEnd(total = 0, last = null, below = 0, viewport = 0, ahead = 6))
        assertFalse(nearEnd(total = 30, last = null, below = 0, viewport = 0, ahead = 6))
        assertFalse(nearEnd(total = 30, last = 4, below = 100, viewport = 0, ahead = 6))
        assertFalse(nearEnd(total = 30, last = 4, below = 100, viewport = 2000, ahead = 6))
        assertTrue(nearEnd(total = 30, last = 24, below = 100, viewport = 2000, ahead = 6))
        // A short list, all on screen.
        assertTrue(nearEnd(total = 3, last = 2, below = -500, viewport = 2000, ahead = 6))
    }

    @Test
    fun aTreeDrawnWholeAsksItsNextPageOnlyNearItsFoot() {
        // The tree and the foot: the tree's end 30 000 px below while it is scrolled through.
        assertFalse(nearEnd(total = 2, last = 0, below = 30_000, viewport = 2000, ahead = 6))
        assertFalse(nearEnd(total = 2, last = 0, below = 2000, viewport = 2000, ahead = 6))
        assertTrue(nearEnd(total = 2, last = 0, below = 1500, viewport = 2000, ahead = 6))
        assertTrue(nearEnd(total = 2, last = 1, below = 0, viewport = 2000, ahead = 6))
    }

    @Test
    fun aTabTappedAgainPopsToItsRootThenScrollsToItsTopThenStays() {
        // Another tab: shown as it was left, pushed or scrolled.
        assertEquals(Retap.Switch, retap(onTab = false, pushed = true, atTop = false))
        assertEquals(Retap.Switch, retap(onTab = false, pushed = false, atTop = true))
        // The tab on screen with levels over its root: back to the root, its scroll kept.
        assertEquals(Retap.PopToRoot, retap(onTab = true, pushed = true, atTop = false))
        assertEquals(Retap.PopToRoot, retap(onTab = true, pushed = true, atTop = true))
        // At its root, scrolled down: to the top.
        assertEquals(Retap.ScrollToTop, retap(onTab = true, pushed = false, atTop = false))
        // At the top already: nothing, pulling refreshes.
        assertEquals(Retap.Stay, retap(onTab = true, pushed = false, atTop = true))
    }
}
