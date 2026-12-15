package io.github.rene.chimera.debug.composition

import android.graphics.Rect
import android.graphics.RectF
import android.os.SystemClock
import android.text.Selection
import android.text.Spannable
import android.view.MotionEvent
import android.view.MotionEvent.ACTION_CANCEL
import android.view.MotionEvent.ACTION_DOWN
import android.view.MotionEvent.ACTION_MOVE
import android.view.MotionEvent.ACTION_UP
import android.view.View
import android.view.View.MeasureSpec
import android.widget.FrameLayout
import android.widget.ScrollView
import android.widget.TextView
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/** 使用 Android 测量、焦点及事件分发。两个替身均不加载文档或启动 Tauri。 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReaderLayerTest {
    private val context = RuntimeEnvironment.getApplication()
    private val host = FrameLayout(context)
    private val mainEvents = mutableListOf<Int>()
    private val readerEvents = mutableListOf<Int>()
    private val textEvents = mutableListOf<Int>()
    private val main = View(context).apply {
        id = View.generateViewId()
        isFocusableInTouchMode = true
        setOnTouchListener { _, event -> mainEvents.add(event.actionMasked) }
        host.addView(this)
    }
    private val paragraph = TextView(context).apply {
        // ScrollView 以 UNSPECIFIED 测量内容高度，让文本自身提供足够的滚动范围。
        minimumHeight = 12000
        setText("合成段落用于验证阅读位置和选区", TextView.BufferType.SPANNABLE)
        setOnTouchListener { _, event -> textEvents.add(event.actionMasked) }
    }
    private val reader = object : ScrollView(context) {
        init {
            isFocusableInTouchMode = true
            addView(paragraph)
        }

        override fun dispatchTouchEvent(ev: MotionEvent): Boolean {
            readerEvents.add(ev.actionMasked)
            return super.dispatchTouchEvent(ev)
        }
    }
    private var releases = 0
    private val layer = ReaderLayer(main, reader) {
        assertNull(reader.parent)
        releases++
    }
    private val viewport = RectF(0f, 0f, 400f, 800f)
    private val page = RectF(20f, 50f, 380f, 750f)
    private var downTime = 0L

    private fun measure(w: Int = 400, h: Int = 800) {
        host.measure(MeasureSpec.makeMeasureSpec(w, MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(h, MeasureSpec.EXACTLY))
        host.layout(0, 0, w, h)
    }

    private fun show(sequence: Long = 1, clip: RectF = page) {
        measure()
        assertTrue(layer.place(sequence, Rect(0, 0, 400, 800), viewport, page, clip))
        measure()
        assertTrue(layer.confirm(sequence, documentReady = true))
    }

    private fun touch(action: Int, x: Int, y: Int) {
        val time = SystemClock.uptimeMillis()
        if (action == ACTION_DOWN) downTime = time
        val event = MotionEvent.obtain(downTime, time, action, x.toFloat(), y.toFloat(), 0)
        try {
            host.dispatchTouchEvent(event)
        } finally {
            event.recycle()
        }
    }

    private fun tap(x: Int, y: Int, inReader: Boolean) {
        mainEvents.clear()
        readerEvents.clear()
        touch(ACTION_DOWN, x, y)
        touch(ACTION_UP, x, y)
        assertEquals("($x,$y)", listOf(ACTION_DOWN, ACTION_UP), if (inReader) readerEvents else mainEvents)
        assertTrue(if (inReader) mainEvents.isEmpty() else readerEvents.isEmpty())
    }

    private fun View.bounds() = Rect(left, top, right, bottom)

    @Test fun siblingsClipHitsAndKeepTheFullScrollViewport() {
        show()
        assertSame(main, host.getChildAt(0))
        assertSame(layer, host.getChildAt(1))
        assertSame(reader, layer.getChildAt(0))
        assertEquals(1, layer.childCount)
        assertThrows(IllegalArgumentException::class.java) { ReaderLayer(main, View(context)) {} }
        assertEquals(2, host.childCount)
        tap(19, 50, false)
        tap(20, 50, true)
        tap(379, 749, true)
        tap(380, 749, false)
        tap(379, 750, false)

        reader.scrollTo(0, 315)
        show(2, RectF(35.2f, 80f, 359.9f, 660f))
        assertTrue(layer.clipChildren)
        assertEquals(Rect(36, 80, 359, 660), layer.bounds())
        assertEquals(Rect(-16, -30, 344, 670), reader.bounds())
        assertEquals(315, reader.scrollY)
        tap(35, 90, false)
        tap(36, 80, true)
        tap(358, 659, true)
        tap(359, 659, false)
        tap(200, 660, false)
        tap(200, 79, false)
    }

    @Test fun viewportOffsetsAndInsetsApplyOnceWithDifferentAxisScales() {
        main.layoutParams = FrameLayout.LayoutParams(900, 1400).apply {
            leftMargin = 15
            topMargin = 20
        }
        measure(1000, 1500)
        // 主视图局部 (20,40) 起，横向每 CSS 像素对应 2px，纵向对应 3px。
        assertTrue(layer.place(1, Rect(20, 40, 820, 1240), RectF(100f, 50f, 500f, 450f),
            RectF(80f, 65f, 540f, 500f), RectF(70f, 60f, 520f, 400f)))
        measure(1000, 1500)
        assertTrue(layer.confirm(1, true))
        assertEquals(Rect(35, 105, 835, 1110), layer.bounds())
        assertEquals(Rect(-40, 0, 880, 1305), reader.bounds())
        tap(34, 105, false)
        tap(35, 105, true)
        tap(834, 1109, true)
        tap(834, 1110, false)
    }

    @Test fun paddedContentFrameDoesNotCountInsetsTwice() {
        val shell = View(context)
        val content = FrameLayout(context).apply {
            setPadding(12, 64, 24, 52)
            addView(shell)
        }
        val sibling = ReaderLayer(shell, View(context)) {}
        fun layout() {
            content.measure(MeasureSpec.makeMeasureSpec(436, MeasureSpec.EXACTLY),
                MeasureSpec.makeMeasureSpec(916, MeasureSpec.EXACTLY))
            content.layout(0, 0, 436, 916)
        }
        layout()
        assertEquals(Rect(12, 64, 412, 864), shell.bounds())
        assertTrue(sibling.place(1, Rect(0, 0, 400, 800), viewport, page, page))
        layout()
        assertTrue(sibling.confirm(1, true))
        assertEquals(Rect(32, 114, 392, 814), sibling.bounds())
        content.setPadding(12, 32, 24, 84)
        layout()
        assertEquals(View.INVISIBLE, sibling.visibility)
        assertTrue(sibling.place(2, Rect(0, 0, 400, 800), viewport, page, page))
        layout()
        assertTrue(sibling.confirm(2, true))
        assertEquals(Rect(32, 82, 392, 782), sibling.bounds())
    }

    @Test fun repeatedGeometryAdvancesSequenceWithoutInterruptingDragOrFocus() {
        show()
        assertTrue(reader.requestFocus())
        touch(ACTION_DOWN, 200, 600)
        touch(ACTION_MOVE, 200, 450)
        val px = Rect(0, 0, 400, 800)
        for (n in 2L..5L) {
            assertTrue(layer.place(n, px, viewport, page, RectF(page)))
            assertTrue(layer.confirm(n, true))
            assertFalse(layer.hide(n - 1))
            assertSame(reader, host.findFocus())
        }
        touch(ACTION_MOVE, 200, 200)
        assertTrue(reader.scrollY > 0)
        assertEquals(listOf(ACTION_DOWN, ACTION_MOVE, ACTION_MOVE), readerEvents)
        assertTrue(layer.place(6, px, viewport, page, RectF(21f, 50f, 380f, 750f)))
        assertEquals(ACTION_CANCEL, readerEvents.last())
        assertEquals(View.INVISIBLE, layer.visibility)
        assertFalse(layer.confirm(5, true))
        measure()
        assertTrue(layer.confirm(6, true))
        touch(ACTION_UP, 200, 180)
        assertEquals(1, readerEvents.count { it == ACTION_CANCEL })
        assertTrue(mainEvents.isEmpty())
    }

    @Test fun modalCancelsAnActualScrollAndConsumesTheOldTailEvenAfterRestore() {
        show()
        assertTrue(reader.canScrollVertically(1))
        touch(ACTION_DOWN, 200, 600)
        touch(ACTION_MOVE, 200, 450)
        touch(ACTION_MOVE, 200, 250)
        assertTrue(reader.scrollY > 0)
        val position = reader.scrollY
        assertTrue(layer.hide(2))
        assertTrue(layer.hide(3))
        assertEquals(listOf(ACTION_DOWN, ACTION_MOVE, ACTION_MOVE, ACTION_CANCEL), readerEvents)
        touch(ACTION_MOVE, 200, 200)
        show(4)
        touch(ACTION_UP, 200, 150)
        assertEquals(listOf(ACTION_DOWN, ACTION_MOVE, ACTION_MOVE, ACTION_CANCEL), readerEvents)
        assertTrue(mainEvents.isEmpty())
        assertEquals(position, reader.scrollY)
        tap(200, 200, true)
    }

    @Test fun selectionDragGetsOneCancelBeforeTheModalTakesNewTouches() {
        show()
        touch(ACTION_DOWN, 50, 80)
        paragraph.parent.requestDisallowInterceptTouchEvent(true)
        Selection.setSelection(paragraph.text as Spannable, 1, 5)
        touch(ACTION_MOVE, 215, 84)
        assertTrue(layer.hide(2))
        assertEquals(listOf(ACTION_DOWN, ACTION_MOVE, ACTION_CANCEL), textEvents)
        touch(ACTION_UP, 215, 84)
        assertTrue(mainEvents.isEmpty())
        tap(215, 84, false)
        assertEquals(listOf(ACTION_DOWN, ACTION_MOVE, ACTION_CANCEL), textEvents)
        show(3)
        assertEquals(1, paragraph.selectionStart)
        assertEquals(5, paragraph.selectionEnd)
        tap(215, 84, true)
    }

    @Test fun hiddenLayerBlocksDescendantsAndReturnsKeyboardFocus() {
        show()
        assertEquals(main.id, layer.accessibilityTraversalAfter)
        assertEquals("阅读正文", layer.contentDescription)
        assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_YES, layer.importantForAccessibility)
        assertTrue(reader.requestFocus())
        assertSame(reader, host.findFocus())
        assertTrue(layer.hide(2))
        assertSame(main, host.findFocus())
        assertFalse(reader.requestFocus())
        assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS, layer.importantForAccessibility)
        assertFalse(host.getFocusables(View.FOCUS_FORWARD).contains(reader))
        show(3)
        assertSame(main, host.findFocus())
        assertTrue(host.getFocusables(View.FOCUS_FORWARD).contains(reader))
        assertTrue(reader.requestFocus())
    }

    @Test fun onlyTheCurrentMeasuredAndReadyPlacementCanShow() {
        measure()
        val px = Rect(0, 0, 400, 800)
        assertTrue(layer.place(1, px, viewport, page, page))
        assertFalse(layer.confirm(1, true))
        measure()
        assertFalse(layer.confirm(1, false))
        tap(200, 200, false)
        assertTrue(layer.hide(2))
        assertFalse(layer.confirm(1, true))
        assertFalse(layer.place(2, px, viewport, page, page))
        tap(200, 200, false)
        show(3)
        assertFalse(layer.hide(1))
        tap(200, 200, true)
        assertTrue(layer.place(4, px, viewport, page, page))
        measure(800, 400)
        assertFalse(layer.confirm(4, true))
        tap(200, 200, false)
    }

    @Test fun invalidGeometryInvalidatesPreviousPlacement() {
        val px = Rect(0, 0, 400, 800)
        var seq = 0L
        fun reject(visible: Rect = px, css: RectF = viewport, area: RectF = page, clip: RectF = page) {
            show(++seq)
            assertFalse(layer.place(++seq, visible, css, area, clip))
            measure()
            assertFalse(layer.confirm(seq, true))
            tap(200, 200, false)
        }
        reject(visible = Rect(-1, 0, 400, 800))
        reject(visible = Rect())
        reject(css = RectF(0f, 0f, Float.POSITIVE_INFINITY, 1f))
        reject(area = RectF(Float.NaN, 0f, 30f, 50f))
        reject(area = RectF(0f, 0f, Float.MAX_VALUE, 300f))
        reject(clip = RectF(0f, 0f, 10f, 10f))
        reject(clip = RectF(20.1f, 50f, 20.9f, 200f))
    }

    @Test fun destroyingDuringATouchReleasesOnceAndLeavesMainAttached() {
        show()
        touch(ACTION_DOWN, 210, 100)
        layer.destroy()
        layer.destroy()
        touch(ACTION_UP, 210, 100)
        assertEquals(listOf(ACTION_DOWN, ACTION_CANCEL), readerEvents)
        assertEquals(1, releases)
        assertNull(layer.parent)
        assertEquals(1, host.childCount)
        assertSame(main, host.getChildAt(0))
        assertFalse(layer.place(2, Rect(0, 0, 400, 800), viewport, page, page))
        assertFalse(layer.confirm(1, true))
        tap(210, 100, false)
    }

    // 仅构造外壳给出的示例矩形。按主视图实测尺寸分类，键盘只缩短可见区域。
    private enum class Shell { PHONE, MEDIUM, WIDE }

    @Test fun sameInstanceAcrossFoldsDensitiesLandscapeAndKeyboard() {
        show()
        reader.scrollTo(0, 510)
        Selection.setSelection(paragraph.text as Spannable, 2, 7)
        var sequence = 1L

        fun resize(w: Int, h: Int, scale: Int, expected: Shell, ime: Int = 0) {
            RuntimeEnvironment.setQualifiers("+${160 * scale}dpi")
            val density = main.resources.displayMetrics.density
            assertEquals(scale.toFloat(), density, 0f)
            measure(w * scale, h * scale)
            assertEquals(w * scale, main.measuredWidth)
            assertEquals(h * scale, main.measuredHeight)
            if (ime == 0) assertEquals(View.INVISIBLE, layer.visibility)
            val width = main.measuredWidth / density
            val height = main.measuredHeight / density
            val shell = when {
                width < 600 || height < 480 -> Shell.PHONE
                width <= 840 -> Shell.MEDIUM
                else -> Shell.WIDE
            }
            assertEquals(expected, shell)
            val left = when (shell) {
                Shell.PHONE -> 0f
                Shell.MEDIUM -> 48f
                Shell.WIDE -> 240f
            }
            val visible = Rect(0, 0, main.width, main.height - ime * scale)
            val css = RectF(0f, 0f, width, height - ime)
            val area = RectF(left, 48f, width, css.bottom - 56f)
            assertTrue(layer.place(++sequence, visible, css, area, area))
            assertEquals(View.INVISIBLE, layer.visibility)
            measure(w * scale, h * scale)
            assertTrue(layer.confirm(sequence, true))
            val x = when (expected) {
                Shell.PHONE -> 0
                Shell.MEDIUM -> 48 * scale
                Shell.WIDE -> 240 * scale
            }
            assertEquals(Rect(x, 48 * scale, w * scale, (h - ime - 56) * scale), layer.bounds())
            assertEquals(layer.width, reader.measuredWidth)
            assertEquals(layer.height, reader.measuredHeight)
            assertSame(reader, layer.getChildAt(0))
            assertSame(main, host.getChildAt(0))
            assertEquals(510, reader.scrollY)
            assertEquals(2, paragraph.selectionStart)
            assertEquals(7, paragraph.selectionEnd)
            tap(x + 1, layer.bottom - 1, true)
            tap(x + 1, layer.bottom, false)
        }

        resize(599, 800, 2, Shell.PHONE)
        resize(600, 800, 2, Shell.MEDIUM)
        resize(840, 800, 1, Shell.MEDIUM)
        resize(841, 800, 1, Shell.WIDE)
        resize(360, 800, 3, Shell.PHONE)
        resize(920, 740, 2, Shell.WIDE)
        resize(360, 800, 3, Shell.PHONE)
        resize(860, 390, 2, Shell.PHONE)
        resize(840, 480, 2, Shell.MEDIUM)
        resize(840, 480, 2, Shell.MEDIUM, ime = 180)
        assertTrue(layer.hide(++sequence))
        resize(840, 480, 2, Shell.MEDIUM)
    }
}
