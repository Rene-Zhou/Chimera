package io.github.rene.chimera.debug.mobileport

import android.content.ComponentCallbacks2
import android.content.res.Configuration
import android.os.Looper
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.annotation.Keep
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import io.github.rene.chimera.debug.BuildConfig
import io.github.rene.chimera.debug.MainActivity

/** 接入主窗口的生命周期，所有书籍操作仍由应用界面发起。 */
@Keep
internal class ReadingFlow(
    private val activity: MainActivity,
    private val main: WebView,
    owner: Long,
) : DefaultLifecycleObserver {
    private var current = true
    val port = AndroidPort(owner, main, ::system)
    private val memory = ReaderMemoryCallbacks(port)

    init {
        check(Looper.myLooper() == Looper.getMainLooper() &&
            activity.packageName == BuildConfig.APPLICATION_ID &&
            main.parent is FrameLayout && main.isAttachedToWindow)
    }

    fun start() {
        port.begin()
        activity.application.registerComponentCallbacks(memory)
        activity.lifecycle.addObserver(this)
    }

    private fun system(result: String) {
        if (!current) return
        when (result) {
            "listening" -> activity.setReaderBack(port::systemBack)
            "disconnected" -> activity.setReaderBack(null)
            "defaultBack" -> {
                activity.setReaderBack(null)
                activity.onBackPressedDispatcher.onBackPressed()
                if (current) activity.setReaderBack(port::systemBack)
            }
            "retire" -> {
                current = false
                activity.setReaderBack(null)
                activity.application.unregisterComponentCallbacks(memory)
                activity.lifecycle.removeObserver(this)
                port.end()
            }
        }
    }

    override fun onPause(owner: LifecycleOwner) {
        port.focusChanged(false)
        port.saveState()
    }
    override fun onResume(owner: LifecycleOwner) = port.focusChanged(true)
}

/** 从运行时低内存到界面隐藏、后台回收都通知同一代宿主。 */
@Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
internal class ReaderMemoryCallbacks(private val port: AndroidPort) : ComponentCallbacks2 {
    override fun onTrimMemory(level: Int) {
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) port.trimMemory()
    }

    override fun onConfigurationChanged(newConfig: Configuration) = Unit
    override fun onLowMemory() = Unit
}
