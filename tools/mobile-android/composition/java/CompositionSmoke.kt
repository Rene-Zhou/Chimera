package io.github.rene.chimera.debug.composition

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.view.ViewGroup
import android.view.ViewTreeObserver
import androidx.core.view.descendants
import io.github.rene.chimera.debug.MainActivity
import io.github.rene.chimera.debug.RustWebView

/** 仅限独立的合成验收包。等待 Wry 自行创建和挂载主视图。 */
class CompositionSmoke : Application(), Application.ActivityLifecycleCallbacks {
    private var generation = 0
    private var releases = 0
    private var probe: CompositionProbe? = null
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
                probe = CompositionProbe(activity, main, ++generation, releases) { releases++ }
            }
        }
        waiting = listener
        root.viewTreeObserver.addOnGlobalLayoutListener(listener)
    }

    override fun onActivityPreDestroyed(activity: Activity) {
        if (activity !is MainActivity) return
        waiting?.let { activity.window.decorView.viewTreeObserver.removeOnGlobalLayoutListener(it) }
        waiting = null
        probe?.destroy()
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
