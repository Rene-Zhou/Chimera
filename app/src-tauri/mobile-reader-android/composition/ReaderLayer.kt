package io.github.rene.chimera.debug.composition

import android.graphics.Rect
import android.graphics.RectF
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.widget.FrameLayout
import kotlin.math.ceil
import kotlin.math.floor

/**
 * 原生阅读视图与主视图的同级布局。主视图已在 FrameLayout 内，阅读视图由调用方独立创建。
 * 外层负责绘制裁剪和命中边界，内层保持完整阅读尺寸。只在视图线程使用。
 */
internal class ReaderLayer(
    private val main: View,
    private val reader: View,
    private val release: () -> Unit,
) : FrameLayout(main.context) {
    private val host = main.parent as FrameLayout
    private var version = 0L
    var pending = false
        private set
    private var destroyed = false
    private var lastTouch: MotionEvent? = null
    private val mainLayout = OnLayoutChangeListener { _, l, t, r, b, oldL, oldT, oldR, oldB ->
        if (l != oldL || t != oldT || r != oldR || b != oldB) conceal()
    }

    init {
        require(reader.parent == null && (0 until host.childCount).none { host.getChildAt(it) is ReaderLayer })
        clipChildren = true
        isMotionEventSplittingEnabled = false
        contentDescription = "阅读正文"
        if (main.id != NO_ID) accessibilityTraversalAfter = main.id
        conceal()
        addView(reader)
        host.addView(this, LayoutParams(0, 0))
        main.addOnLayoutChangeListener(mainLayout)
    }

    /**
     * visible 是主视图局部可见像素（已扣系统遮挡），其余三个矩形共用 CSS 坐标系。
     * clip 是外壳扣除工具栏等遮挡后留下的矩形。同一文档的相同像素布局允许连续确认。
     * 换文档前必须先 hide。新布局即使无效，也会使旧确认失效。
     */
    fun place(sequence: Long, visible: Rect, viewport: RectF, page: RectF, clip: RectF): Boolean {
        if (destroyed || sequence <= version) return false
        version = sequence
        fun reject(): Boolean {
            conceal()
            return false
        }
        if (visible.isEmpty || !Rect(0, 0, main.width, main.height).contains(visible)) return reject()
        if (!viewport.valid() || !page.valid() || !clip.valid()) return reject()

        // 横纵比可能不同。相对可见原点映射，裁剪向内取整，避免多截走壳的一像素。
        val sx = visible.width() / viewport.width().toDouble()
        val sy = visible.height() / viewport.height().toDouble()
        fun x(value: Float) = (value.toDouble() - viewport.left) * sx
        fun y(value: Float) = (value.toDouble() - viewport.top) * sy
        val frame = Rect(
            floor(x(page.left)).toInt(), floor(y(page.top)).toInt(),
            ceil(x(page.right)).toInt(), ceil(y(page.bottom)).toInt(),
        )
        // Android 的 measured size 只有低 24 位可表示尺寸。先在 Long 中检查跨度。
        if (frame.right.toLong() - frame.left !in 1L..MEASURED_SIZE_MASK.toLong() ||
            frame.bottom.toLong() - frame.top !in 1L..MEASURED_SIZE_MASK.toLong()) return reject()
        val window = Rect(
            ceil(x(maxOf(clip.left, page.left))).toInt(),
            ceil(y(maxOf(clip.top, page.top))).toInt(),
            floor(x(minOf(clip.right, page.right))).toInt(),
            floor(y(minOf(clip.bottom, page.bottom))).toInt(),
        )
        if (window.isEmpty || !window.intersect(0, 0, visible.width(), visible.height())) return reject()

        val x0 = main.left + visible.left + window.left
        val y0 = main.top + visible.top + window.top
        if (visibility == VISIBLE && left == x0 && top == y0 &&
            width == window.width() && height == window.height() &&
            reader.left == frame.left - window.left && reader.top == frame.top - window.top &&
            reader.width == frame.width() && reader.height == frame.height()) {
            pending = true
            return true
        }
        conceal()
        reader.layoutParams = LayoutParams(frame.width(), frame.height(), Gravity.TOP or Gravity.LEFT).apply {
            leftMargin = frame.left - window.left
            topMargin = frame.top - window.top
        }
        layoutParams = LayoutParams(window.width(), window.height(), Gravity.TOP or Gravity.LEFT).apply {
            // FrameLayout 在定位子视图时还会加上自身的安全区内边距。
            leftMargin = x0 - host.paddingLeft
            topMargin = y0 - host.paddingTop
        }
        pending = true
        return true
    }

    /** 仅在本次测量和文档均就绪后放开输入。 */
    fun confirm(sequence: Long, documentReady: Boolean): Boolean {
        if (!pending || sequence != version || !documentReady || isLayoutRequested) return false
        pending = false
        descendantFocusability = FOCUS_AFTER_DESCENDANTS
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES
        visibility = VISIBLE
        return true
    }

    /** 在展示模态遮罩或开始尺寸切换前同步调用。 */
    fun hide(sequence: Long): Boolean {
        if (destroyed || sequence <= version) return false
        version = sequence
        conceal()
        return true
    }

    private fun conceal() {
        pending = false
        lastTouch?.let { event ->
            lastTouch = null
            event.action = MotionEvent.ACTION_CANCEL
            super.dispatchTouchEvent(event)
            event.recycle()
        }
        val returnFocus = hasFocus()
        descendantFocusability = FOCUS_BLOCK_DESCENDANTS
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        visibility = INVISIBLE
        if (returnFocus) main.requestFocus()
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        // 父容器仍可能将旧序列的尾部发给本层，恢复后也必须等新的 DOWN。
        if (visibility != VISIBLE || (lastTouch == null && event.actionMasked != MotionEvent.ACTION_DOWN)) {
            return true
        }
        lastTouch?.recycle()
        lastTouch = when (event.actionMasked) {
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> null
            else -> MotionEvent.obtain(event)
        }
        super.dispatchTouchEvent(event)
        return true
    }

    /** 先停止交互并移除阅读视图，最后释放一次，壳视图继续工作。 */
    fun destroy() {
        if (destroyed) return
        destroyed = true
        conceal()
        main.removeOnLayoutChangeListener(mainLayout)
        host.removeView(this)
        removeView(reader)
        release()
    }

    private fun RectF.valid() = width().isFinite() && height().isFinite() && !isEmpty
}
