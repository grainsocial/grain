package social.grain

/**
 * How a tab's stack moves as its top changes, worked out in the composition
 * that sees the change (`step`), so the level gone back from stays composed
 * through its slide and the slide starts that same frame: pushed, the new
 * top slides in over the one `under` it (from 1 to 0, a fraction of the
 * width); gone back, the one `leaving` slides off over the new top (from 0
 * to 1). A slide settles (`settle`) once it is done, unless another began,
 * answering the levels gone meanwhile, their saved state to drop.
 * Levels are told apart by identity.
 */
class StackMotion<T>(initial: List<T>) {
    /** The stack as last seen. */
    var stack: List<T> = initial
        private set

    /** The level gone back from, sliding off; null when none is. */
    var leaving: T? = null
        private set

    /** The level a new top slides in over; null when none does. */
    var under: T? = null
        private set

    /** Where the slide starts and ends, as a fraction of the width. */
    var from = 0f
        private set
    var to = 0f
        private set

    /** Which slide this is: each change of the top, a new one. */
    var slide = 0
        private set

    /** Whether a level is sliding. */
    val moving: Boolean get() = leaving != null || under != null

    /** See the stack as it is now; true where its top changed, a new slide (or none, as for a level swapped in) begun. */
    fun step(now: List<T>): Boolean {
        val before = stack
        val was = before.lastOrNull()
        val top = now.lastOrNull()
        if (was === top) {
            stack = now
            return false
        }
        stack = now
        slide += 1
        for (level in before) if (now.none { it === level } && left.none { it === level }) left += level
        leaving = null
        under = null
        when {
            now.size > before.size && now.getOrNull(before.size - 1) === was -> {
                under = was
                from = 1f
                to = 0f
            }
            now.size < before.size && was != null && before.any { it === top } -> {
                leaving = was
                from = 0f
                to = 1f
            }
            else -> {
                from = 0f
                to = 0f
            }
        }
        return true
    }

    /**
     * Slide `which` is done: the level it left goes, unless a later slide
     * began. Answers the levels gone from the stack since the last slide
     * settled, whose saved state can go now none of them is drawn (each
     * slide's, where quick backs cut one short); null where it did not settle.
     */
    fun settle(which: Int): List<T>? {
        if (which != slide) return null
        leaving = null
        under = null
        val gone = left.filter { level -> stack.none { it === level } }
        left.clear()
        return gone
    }

    // The levels gone from the stack whose slide has not settled yet.
    private val left = mutableListOf<T>()
}

/**
 * Whether a lazy list, `total` items long, its last on screen `last` (null:
 * none yet) reaching `below` pixels past the viewport's end, wants its next
 * page: measured, within `ahead` items of its end, and that last item's own
 * end within a viewport of the view. A tree drawn whole is one item, its
 * end far below while it is scrolled through: its next page waits for it.
 */
fun nearEnd(total: Int, last: Int?, below: Int, viewport: Int, ahead: Int): Boolean =
    total > 0 && last != null && viewport > 0 && total - 1 - last < ahead && below < viewport

/** What a tap on a tab does (`retap`). */
enum class Retap { Switch, PopToRoot, ScrollToTop, Stay }

/**
 * What a tap on a tab does, as Instagram and Bluesky do: another tab (not
 * `onTab`) shows; the tab on screen, with levels `pushed` over its root,
 * goes back to the root; at its root, scrolls it to its top, unless it is
 * `atTop` already: then nothing, pulling being what refreshes.
 */
fun retap(onTab: Boolean, pushed: Boolean, atTop: Boolean): Retap = when {
    !onTab -> Retap.Switch
    pushed -> Retap.PopToRoot
    !atTop -> Retap.ScrollToTop
    else -> Retap.Stay
}
