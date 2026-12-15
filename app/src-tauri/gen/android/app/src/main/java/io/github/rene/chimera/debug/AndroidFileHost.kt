package io.github.rene.chimera.debug

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.os.Looper
import androidx.annotation.Keep
import java.lang.ref.WeakReference

/** JNI 仅持有本适配器。Activity 重建时更换弱引用，文件服务始终使用应用上下文。 */
@Keep
internal class AndroidFileHost(activity: MainActivity) : Application.ActivityLifecycleCallbacks {
    private val application = activity.application
    private var current = WeakReference(activity)
    private var request: Long? = null

    init {
        application.registerActivityLifecycleCallbacks(this)
        bind(activity)
    }

    private external fun picked(token: Long, selection: BookSelection?)

    private external fun viewed(selection: BookSelection)
    private external fun closeViews()

    private fun bind(activity: MainActivity) {
        check(Looper.myLooper() == Looper.getMainLooper())
        current = WeakReference(activity)
        activity.bindHost(
            picked = {
                val selection = activity.consumePicked()
                if (current.get() === activity) finish(selection)
            },
            view = { selection ->
                if (BuildConfig.ACCEPT_VIEW && current.get() === activity) viewed(selection)
            },
            save = {},
        )
    }

    private fun finish(selection: BookSelection?) {
        val token = request ?: return
        request = null
        picked(token, selection)
    }

    fun pick(token: Long): Boolean {
        check(Looper.myLooper() == Looper.getMainLooper())
        val activity = current.get() ?: return false
        if (request != null || activity.isDestroyed || activity.isFinishing) return false
        request = token
        try {
            if (activity.pick()) return true
            request = null
            return false
        } catch (error: RuntimeException) {
            request = null
            throw error
        }
    }

    override fun onActivityCreated(activity: Activity, state: Bundle?) {
        if (activity is MainActivity && activity !== current.get()) bind(activity)
    }

    override fun onActivityDestroyed(activity: Activity) {
        if (activity === current.get()) {
            current.clear()
            if (!activity.isChangingConfigurations) {
                finish(null)
                if (BuildConfig.ACCEPT_VIEW) closeViews()
            }
        }
    }

    override fun onActivityStarted(activity: Activity) {}
    override fun onActivityResumed(activity: Activity) {}
    override fun onActivityPaused(activity: Activity) {}
    override fun onActivityStopped(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}

    // 以下入口仅供 Rust 文件工作线程调用。首次访问才打开私有数据库。
    private val files by lazy { AndroidBookFiles(application) }
    fun keptHandles() = files.keptHandles()
    fun stage(selection: BookSelection) = files.stage(selection)
    fun open(handle: String): Int {
        val descriptor = files.open(handle)
        try {
            return descriptor.detachFd()
        } catch (error: Throwable) {
            descriptor.close()
            throw error
        }
    }
    fun commit(handle: String) = files.commit(handle)
    fun discard(handle: String) = files.discard(handle)
    fun forget(handle: String) = files.forget(handle)
    fun close() = files.close()
}
