package io.github.rene.chimera.debug.reader

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.view.ViewGroup
import android.view.ViewTreeObserver
import androidx.core.view.descendants
import io.github.rene.chimera.debug.MainActivity
import io.github.rene.chimera.debug.RustWebView

/** 仅验收包注册。等待 Wry 挂好主视图，不替换它的 client 或加载地址。 */
class ReaderSmoke : Application(), Application.ActivityLifecycleCallbacks {
    private var generation = 0
    private var released = 0
    private var page = Trail.FIRST
    private var dark = false
    private var probe: ReaderProbe? = null
    private var waiting: ViewTreeObserver.OnGlobalLayoutListener? = null

    override fun onCreate() {
        super.onCreate()
        registerActivityLifecycleCallbacks(this)
    }

    override fun onActivityPostCreated(activity: Activity, state: Bundle?) {
        if (activity !is MainActivity) return
        val root = activity.findViewById<ViewGroup>(android.R.id.content)
        val listener = object : ViewTreeObserver.OnGlobalLayoutListener {
            override fun onGlobalLayout() {
                val main = root.descendants.filterIsInstance<RustWebView>().singleOrNull() ?: return
                if (!main.isLaidOut || main.width == 0) return
                root.viewTreeObserver.removeOnGlobalLayoutListener(this)
                waiting = null
                probe = ReaderProbe(activity, main, ++generation, released, page, dark) { released++ }
            }
        }
        waiting = listener
        root.viewTreeObserver.addOnGlobalLayoutListener(listener)
    }

    override fun onActivityPreDestroyed(activity: Activity) {
        if (activity !is MainActivity) return
        waiting?.let { activity.window.decorView.viewTreeObserver.removeOnGlobalLayoutListener(it) }
        waiting = null
        probe?.let {
            page = it.page
            dark = it.dark
            it.destroy()
        }
        probe = null
    }

    override fun onActivityCreated(activity: Activity, state: Bundle?) {}
    override fun onActivityStarted(activity: Activity) {}
    override fun onActivityResumed(activity: Activity) {}
    override fun onActivityPaused(activity: Activity) {}
    override fun onActivityStopped(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
    override fun onActivityDestroyed(activity: Activity) {}
}
