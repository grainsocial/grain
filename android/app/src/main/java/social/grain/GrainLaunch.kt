package social.grain

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.os.SystemClock
import android.view.View
import android.view.animation.PathInterpolator
import androidx.core.content.res.ResourcesCompat

/**
 * Grain's launch screen, which the shell keeps up until grain.social's first
 * page can be seen ([MainActivity.onCreateLaunchView]): Grain's background
 * (`launch_background`, the color alone the theme's splash shows, so this
 * carries on from it unseen), then "grain" rising in letter by letter, then,
 * if the page is still on its way, a bar sweeping under it. With animations
 * off (Remove animations), the wordmark is there at once and nothing moves.
 * iOS's `GrainLaunch` draws the same.
 */
class GrainLaunch(context: Context) : View(context) {
    private val density = resources.displayMetrics.density
    private val size = SIZE * density

    private val mark = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = ResourcesCompat.getFont(context, R.font.syne_extrabold)
        textSize = size
        letterSpacing = TRACKING
        color = context.getColor(R.color.launch_mark)
    }
    private val track = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = context.getColor(R.color.launch_track) }
    private val bar = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = context.getColor(R.color.launch_bar) }

    /** Where each letter starts, kerned and tracked as the whole word is, and the word's width. */
    private val starts = FloatArray(WORD.length) { mark.getRunAdvance(WORD, 0, WORD.length, 0, WORD.length, false, it) }
    private val wordWidth = mark.getRunAdvance(WORD, 0, WORD.length, 0, WORD.length, false, WORD.length)

    private val still = !ValueAnimator.areAnimatorsEnabled()
    private var start = -1L
    private val rise = PathInterpolator(0.2f, 0.8f, 0.2f, 1f)
    private val sweep = PathInterpolator(0.45f, 0.05f, 0.55f, 0.95f)
    private val trackBox = RectF()
    private val trackShape = Path()

    init {
        setBackgroundColor(context.getColor(R.color.launch_background))
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
    }

    override fun onDraw(canvas: Canvas) {
        val now = SystemClock.uptimeMillis()
        if (start < 0) start = now
        val t = if (still) Float.MAX_VALUE else (now - start) / 1000f
        val gap = GAP * density
        val barHeight = BAR_HEIGHT * density
        val top = height / 2f - (size + gap + barHeight) / 2f - RAISED * density
        val metrics = mark.fontMetrics
        val baseline = top + size / 2f - (metrics.ascent + metrics.descent) / 2f
        val left = (width - wordWidth) / 2f
        for (i in WORD.indices) {
            val p = rise.getInterpolation(((t - i * STAGGER) / RISE_FOR).coerceIn(0f, 1f))
            mark.alpha = (p * 255).toInt()
            canvas.drawText(WORD, i, i + 1, left + starts[i], baseline + (1 - p) * LIFT * density, mark)
        }
        if (still) return
        val shown = ((t - BAR_AT) / BAR_IN).coerceIn(0f, 1f)
        if (shown > 0f) {
            val barWidth = BAR_WIDTH * density
            val round = barHeight / 2f
            val barTop = top + size + gap
            trackBox.set((width - barWidth) / 2f, barTop, (width + barWidth) / 2f, barTop + barHeight)
            track.alpha = (shown * 255).toInt()
            bar.alpha = track.alpha
            canvas.drawRoundRect(trackBox, round, round, track)
            val dash = barWidth * 0.45f
            val x = trackBox.left + (-1.1f + 3.5f * sweep.getInterpolation(((t - BAR_AT) / SWEEP) % 1f)) * dash
            canvas.save()
            trackShape.reset()
            trackShape.addRoundRect(trackBox, round, round, Path.Direction.CW)
            canvas.clipPath(trackShape)
            canvas.drawRoundRect(x, barTop, x + dash, barTop + barHeight, round, round, bar)
            canvas.restore()
        }
        postInvalidateOnAnimation()
    }

    private companion object {
        const val WORD = "grain"
        /** The wordmark's size (dp) and tracking (em), as grain.social's: Syne ExtraBold, -0.035em. */
        const val SIZE = 64f
        const val TRACKING = -0.035f
        /** Each letter rises this far (dp), over [RISE_FOR] seconds, [STAGGER] after the one before. */
        const val LIFT = 20f
        const val RISE_FOR = 0.55f
        const val STAGGER = 0.07f
        /** The bar comes in at [BAR_AT], over [BAR_IN], and sweeps once every [SWEEP] (seconds). */
        const val BAR_AT = 0.9f
        const val BAR_IN = 0.25f
        const val SWEEP = 1.1f
        const val BAR_WIDTH = 56f
        const val BAR_HEIGHT = 3f
        const val GAP = 26f
        /** The wordmark sits a little above the middle (dp), as an eye takes the middle. */
        const val RAISED = 20f
    }
}
