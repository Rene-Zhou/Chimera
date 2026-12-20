package io.github.rene.chimera.debug.composition

import android.graphics.Rect
import android.graphics.RectF
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewTreeObserver
import android.webkit.WebView
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import io.github.rene.chimera.debug.MainActivity
import io.github.rene.chimera.debug.RustWebView
import kotlin.math.ceil
import kotlin.math.roundToInt

/** 在主视图原来的父容器中观察实际测量与分发。所有操作均来自验收控件或系统事件。 */
internal class CompositionProbe(
    private val activity: MainActivity,
    private val main: RustWebView,
    private val generation: Int,
    private var releases: Int,
    released: () -> Unit,
) : ViewTreeObserver.OnPreDrawListener {
    private val host = main.parent as FrameLayout
    private val reader = WebView(activity)
    private val layer: ReaderLayer = ReaderLayer(main, reader) {
        check(reader.parent == null)
        reader.destroy()
        releases++
        released()
    }
    private val status = TextView(activity).apply {
        textSize = 11f
        setTextColor(0xffffffff.toInt())
        setPadding(dp(6), 0, 0, 0)
    }
    private val controls = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(0xff172535.toInt())
    }
    private val overlay = TextView(activity).apply {
        visibility = View.GONE
        setBackgroundColor(0xfff4e2b2.toInt())
        setTextColor(0xff172535.toInt())
        text = "遮挡 · 点击验证"
        gravity = Gravity.CENTER
        setOnClickListener { text = "遮挡 · 已接收点击" }
    }
    private var sequence = 0L
    private var documentReady = false
    private var covered = false
    private var armed = false
    private var destroyed = false
    private var selected = 0
    private var landscape = false
    private var dragging = false
    private var downs = 0
    private var ups = 0
    private var cancels = 0
    private var repeats = 0
    private var dragStart = 0
    private val density get() = main.resources.displayMetrics.density
    private fun dp(value: Int) = (value * density).roundToInt()

    init {
        controls.addView(status, -1, dp(80))
        row("599", "600", "840", "841", "全宽") { index ->
            selected = listOf(599, 600, 840, 841, 0)[index]
            main.requestLayout()
        }
        row("横屏容器", "拖动遮挡", "显隐", "重建", "销毁") { index ->
            when (index) {
                0 -> {
                    landscape = !landscape
                    selected = 0
                }
                1 -> if (!destroyed && !covered) armed = !armed
                2 -> if (!destroyed) cover(!covered)
                3 -> activity.recreate()
                4 -> releaseReader()
            }
            host.invalidate()
        }
        host.addView(controls, FrameLayout.LayoutParams(-1, -2, Gravity.TOP or Gravity.LEFT))
        host.addView(overlay, FrameLayout.LayoutParams(dp(200), dp(64), Gravity.TOP or Gravity.LEFT).apply {
            leftMargin = dp(48)
            topMargin = dp(190)
        })
        reader.setOnTouchListener { _, event ->
            dragging = event.actionMasked == MotionEvent.ACTION_MOVE
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downs++
                    dragStart = reader.scrollY
                }
                MotionEvent.ACTION_UP -> ups++
                MotionEvent.ACTION_CANCEL -> cancels++
                MotionEvent.ACTION_MOVE -> {
                    // 等当前 MOVE 分发结束，避免重入。仅在手势仍在进行时遮挡。
                    if (armed && reader.scrollY != dragStart) {
                        reader.post {
                            if (armed && dragging && !destroyed) cover(true)
                        }
                    }
                }
            }
            host.invalidate()
            false
        }
        host.viewTreeObserver.addOnPreDrawListener(this)
        reader.loadSample {
            if (!destroyed) {
                documentReady = true
                host.invalidate()
            }
        }
    }

    private fun cover(show: Boolean) {
        armed = false
        covered = show
        if (show) {
            layer.hide(++sequence)
            overlay.text = "遮挡 · 点击验证"
        }
        overlay.visibility = if (show) View.VISIBLE else View.GONE
        host.invalidate()
    }

    private fun row(vararg labels: String, command: (Int) -> Unit) {
        val row = LinearLayout(activity)
        labels.forEachIndexed { index, label ->
            val button = Button(activity).apply {
                text = label
                textSize = 12f
                setPadding(0, 0, 0, 0)
                setOnClickListener { command(index) }
            }
            row.addView(button, LinearLayout.LayoutParams(0, -1, 1f))
        }
        controls.addView(row, -1, dp(38))
    }

    private fun place(): Boolean {
        val area = RectF(0f, 0f, main.width.toFloat(), main.height.toFloat())
        val page = RectF(dp(22).toFloat(), (controls.bottom - main.top).toFloat(),
            area.right - dp(22), area.bottom - dp(44))
        val clip = RectF(page).apply { inset(0f, dp(6).toFloat()) }
        return layer.place(++sequence, Rect(0, 0, main.width, main.height), area, page, clip)
    }

    override fun onPreDraw(): Boolean {
        val width = host.width - host.paddingLeft - host.paddingRight
        val height = host.height - host.paddingTop - host.paddingBottom
        // 非整数密度下让 600 和 840 的实测浮点 dp 也落在中屏区间。
        val desiredWidth = when (selected) {
            0 -> width
            600 -> ceil(selected * density).toInt()
            840 -> (selected * density).toInt()
            else -> dp(selected)
        }.coerceAtMost(width)
        val desiredHeight = if (landscape) minOf(dp(390), height) else height
        if (desiredWidth > 0 && desiredHeight > 0 &&
            (main.width != desiredWidth || main.height != desiredHeight)) {
            if (!destroyed) layer.hide(++sequence)
            main.layoutParams = main.layoutParams.apply {
                this.width = desiredWidth
                this.height = desiredHeight
            }
            return false
        }
        if (!destroyed && !covered && controls.isLaidOut && !controls.isLayoutRequested) {
            if (layer.visibility != View.VISIBLE) {
                if (!layer.pending) place()
                layer.confirm(sequence, documentReady)
            } else if (dragging && place() && layer.confirm(sequence, documentReady)) {
                repeats++
            }
        }
        renderStatus()
        return true
    }

    private fun renderStatus() {
        val position = IntArray(2)
        main.getLocationInWindow(position)
        val safe = ViewCompat.getRootWindowInsets(host)?.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or
                WindowInsetsCompat.Type.ime()
        )
        val focus = when {
            main.hasFocus() -> "Wry"
            !destroyed && reader.hasFocus() -> "reader"
            else -> "-"
        }
        val mode = when {
            destroyed -> "destroyed"
            covered -> "hidden"
            armed -> "armed"
            layer.isShown -> "shown"
            else -> "waiting ${reader.progress} / ${reader.contentHeight} / $documentReady"
        }
        val info = """
            #$generation M${System.identityHashCode(main)} ${main.javaClass.simpleName} → ${host.javaClass.simpleName} · released $releases
            safe ${safe?.left},${safe?.top},${safe?.right},${safe?.bottom} · main ${position.joinToString()} · ×$density
            ${if (selected == 0) "max" else selected} → ${main.width}×${main.height}px · ${(main.width / density).roundToInt()}×${(main.height / density).roundToInt()}dp
            R${System.identityHashCode(reader)} ${layer.left},${layer.top} ${layer.width}×${layer.height} · $mode
            ↓$downs ↑$ups cancel $cancels same $repeats y ${if (destroyed) "-" else reader.scrollY} focus $focus
        """.trimIndent()
        if (info != status.text.toString()) status.text = info
    }

    private fun releaseReader() {
        if (destroyed) return
        cover(false)
        destroyed = true
        layer.destroy()
        check(layer.parent == null)
    }

    fun destroy() {
        host.viewTreeObserver.removeOnPreDrawListener(this)
        releaseReader()
        host.removeView(controls)
        host.removeView(overlay)
    }
}
