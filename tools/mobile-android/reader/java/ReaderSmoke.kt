package io.github.rene.chimera.debug.reader

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import java.util.concurrent.Executors
import android.view.ViewGroup
import android.view.ViewTreeObserver
import androidx.core.view.descendants
import io.github.rene.chimera.debug.MainActivity
import io.github.rene.chimera.debug.RustWebView

/** 仅验收包注册。等待 Wry 挂好主视图，不替换它的 client 或加载地址。 */
class ReaderSmoke : Application(), Application.ActivityLifecycleCallbacks {
    private var generation = 0
    private var released = 0
    private var page = firstPage
    private val worker = Executors.newSingleThreadExecutor()
    private val ui = Handler(Looper.getMainLooper())
    private var owner = 0L
    // 只在 worker 读写。旧视图可能在 open 完成、主线程接收之前已经销毁。
    private var opened: ReaderResources? = null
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
                generation++
                mount(activity, main)
            }
        }
        waiting = listener
        root.viewTreeObserver.addOnGlobalLayoutListener(listener)
    }

    private fun mount(activity: MainActivity, main: RustWebView) {
        val id = ++owner
        val target = page
        worker.execute {
            retire()
            val source = try {
                openSource(this, target, id)
            } catch (_: Exception) {
                null
            } catch (_: UnsatisfiedLinkError) {
                null
            }
            opened = source
            ui.post {
                if (id != owner) return@post
                if (source == null) {
                    Toast.makeText(this, "阅读测试宿主启动失败", Toast.LENGTH_LONG).show()
                    return@post
                }
                probe = ReaderProbe(activity, main, generation, released, target, dark, source,
                    switch = { next ->
                        val old = probe ?: return@ReaderProbe
                        dark = old.dark
                        old.destroy()
                        probe = null
                        page = next
                        mount(activity, main)
                    },
                    onRelease = {
                        released++
                        worker.execute { if (source === opened) retire() }
                    },
                )
            }
        }
    }

    private fun retire() {
        opened?.let {
            it.close()
            it.shutdown()
        }
        opened = null
    }

    override fun onActivityPreDestroyed(activity: Activity) {
        if (activity !is MainActivity) return
        owner++
        waiting?.let { activity.window.decorView.viewTreeObserver.removeOnGlobalLayoutListener(it) }
        waiting = null
        probe?.let {
            page = it.page
            dark = it.dark
            it.destroy()
        }
        probe = null
        worker.execute { retire() }
    }

    override fun onActivityCreated(activity: Activity, state: Bundle?) {}
    override fun onActivityStarted(activity: Activity) {}
    override fun onActivityResumed(activity: Activity) {}
    override fun onActivityPaused(activity: Activity) {}
    override fun onActivityStopped(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
    override fun onActivityDestroyed(activity: Activity) {}
}
