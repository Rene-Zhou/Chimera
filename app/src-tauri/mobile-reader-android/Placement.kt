package io.github.rene.chimera.debug.mobileport

import android.graphics.Rect
import android.graphics.RectF
import android.view.View
import android.view.View.MeasureSpec
import android.widget.FrameLayout
import io.github.rene.chimera.debug.composition.ReaderLayer
import org.json.JSONObject

/** Prepare 只计算像素范围，不提交布局。Apply 重新核对测量，确认前完成同步排版。 */
internal class Placement(private val main: View, private val layer: ReaderLayer) {
    private data class Plan(
        val seq: Int, val pixels: Rect, val viewport: RectF, val page: RectF,
        val clip: RectF, val show: Boolean,
    )

    private var prepared: Plan? = null
    private var version = 0L

    fun hide(): Boolean {
        prepared = null
        return layer.hide(++version)
    }

    private fun rect(obj: JSONObject): RectF {
        val x = obj.getDouble("x")
        val y = obj.getDouble("y")
        return RectF(x.toFloat(), y.toFloat(), (x + obj.getDouble("width")).toFloat(),
            (y + obj.getDouble("height")).toFloat()).also {
            require(!it.isEmpty && it.width().isFinite() && it.height().isFinite())
        }
    }

    private fun measure(seq: Int, layout: JSONObject?): Plan {
        if (layout == null) return Plan(seq, Rect(), RectF(), RectF(), RectF(), false)
        val visible = Rect()
        require(main.getLocalVisibleRect(visible))
        val viewport = rect(layout.getJSONObject("viewport"))
        val page = rect(layout.getJSONObject("rect"))
        val clip = RectF(page)
        require(clip.intersect(viewport))
        val overlays = layout.getJSONArray("overlays")
        require(overlays.length() <= 16)
        // ReaderLayer 只支持矩形。每次保留不与遮挡相交的最大一侧，内部滚动尺寸不变。
        for (i in 0 until overlays.length()) {
            val r = rect(overlays.getJSONObject(i))
            if (!r.intersect(clip)) continue
            val safe = listOf(
                RectF(clip).apply { left = r.right }, RectF(clip).apply { right = r.left },
                RectF(clip).apply { top = r.bottom }, RectF(clip).apply { bottom = r.top },
            ).maxBy { it.width() * it.height() }
            require(!safe.isEmpty)
            clip.set(safe)
        }
        return Plan(seq, visible, viewport, page, clip, layout.getBoolean("visible"))
    }

    fun prepare(seq: Int, layout: JSONObject?) {
        prepared = measure(seq, layout)
    }

    fun apply(seq: Int, layout: JSONObject?): Boolean {
        val plan = prepared ?: return false
        prepared = null
        if (plan != measure(seq, layout)) return false
        if (layout == null) return hide()
        val id = ++version
        if (!layer.place(id, plan.pixels, plan.viewport, plan.page, plan.clip)) return false
        val host = main.parent as FrameLayout
        val p = layer.layoutParams as FrameLayout.LayoutParams
        val x = host.paddingLeft + p.leftMargin
        val y = host.paddingTop + p.topMargin
        layer.measure(MeasureSpec.makeMeasureSpec(p.width, MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(p.height, MeasureSpec.EXACTLY))
        layer.layout(x, y, x + p.width, y + p.height)
        if (layer.isLayoutRequested || layer.width != p.width || layer.height != p.height) return false
        return if (plan.show) layer.confirm(id, true) else layer.visibility == View.INVISIBLE
    }
}
