package io.github.rene.chimera.debug.readerport

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.ViewGroup
import android.view.ViewTreeObserver
import androidx.core.view.descendants
import io.github.rene.chimera.debug.MainActivity
import io.github.rene.chimera.debug.RustWebView
import java.util.concurrent.Executors

internal object RuntimeFixture {
    external fun register(app: Application): Boolean
    external fun prepare(app: Application, owner: Long): Boolean
    external fun start(owner: Long, port: Any): String?
    external fun request(owner: Long, kind: Int, input: String): String?
    external fun await_result(owner: Long): String?
    external fun stop(owner: Long): Boolean
}

/** 仅在专用清单注册。先等 Wry 就位和旧工作线程退出，再为新窗口启动。 */
class RuntimeSmoke : Application(), Application.ActivityLifecycleCallbacks {
    private val worker = Executors.newSingleThreadExecutor()
    private val ui = Handler(Looper.getMainLooper())
    private var next = 0L
    private var joined = 0
    private var waiting: ViewTreeObserver.OnGlobalLayoutListener? = null
    private var pending: (() -> Unit)? = null
    private var active: Probe? = null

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
                pending = {
                    val probe = Probe(activity, main, ++next, joined, worker)
                    active = probe
                    probe.start()
                }
                attach()
            }
        }
        waiting = listener
        root.viewTreeObserver.addOnGlobalLayoutListener(listener)
    }

    private fun attach() {
        if (active != null) return
        val start = pending
        pending = null
        start?.invoke()
    }

    override fun onActivityPreDestroyed(activity: Activity) {
        if (activity !is MainActivity) return
        waiting?.let { activity.window.decorView.viewTreeObserver.removeOnGlobalLayoutListener(it) }
        waiting = null
        pending = null
        val old = active ?: return
        old.stop { joinedWorker ->
            ui.post {
                if (active === old) {
                    if (joinedWorker) joined++
                    active = null
                    attach()
                }
            }
        }
    }

    override fun onActivityPaused(activity: Activity) {
        if (activity is MainActivity) active?.focus(false)
    }
    override fun onActivityResumed(activity: Activity) {
        if (activity is MainActivity) active?.focus(true)
    }
    override fun onActivityStopped(activity: Activity) {
        if (activity is MainActivity) active?.save()
    }
    override fun onActivityCreated(activity: Activity, state: Bundle?) {}
    override fun onActivityStarted(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
    override fun onActivityDestroyed(activity: Activity) {}
}
