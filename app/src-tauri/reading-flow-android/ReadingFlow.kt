package io.github.rene.chimera.debug.mobileport

import android.content.ComponentCallbacks2
import android.content.res.Configuration
import android.os.Looper
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.annotation.Keep
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import io.github.rene.chimera.debug.BuildConfig
import io.github.rene.chimera.debug.MainActivity

/** 接入主窗口的生命周期，所有书籍操作仍由应用界面发起。 */
@Keep
internal class ReadingFlow(
    private val activity: ComponentActivity,
    main: WebView,
    owner: Long,
    private val setReaderBack: ((() -> Unit)?) -> Unit,
) : DefaultLifecycleObserver {
    constructor(activity: MainActivity, main: WebView, owner: Long) :
        this(activity, main, owner, activity::setReaderBack)

    private var current = false
    val port = AndroidPort(owner, main, ::system)
    private val memory = ReaderMemoryCallbacks(port)

    init {
        check(Looper.myLooper() == Looper.getMainLooper() &&
            activity.packageName == BuildConfig.APPLICATION_ID &&
            activity.lifecycle.currentState != Lifecycle.State.DESTROYED &&
            main.parent is FrameLayout && main.isAttachedToWindow)
    }

    fun start() {
        if (current || activity.lifecycle.currentState == Lifecycle.State.DESTROYED) return
        current = true
        port.begin()
        activity.application.registerComponentCallbacks(memory)
        activity.lifecycle.addObserver(this)
    }

    internal fun system(result: String) {
        if (!current) return
        when (result) {
            "listening" -> setReaderBack(port::systemBack)
            "disconnected" -> setReaderBack(null)
            "defaultBack" -> {
                setReaderBack(null)
                activity.onBackPressedDispatcher.onBackPressed()
                if (current) setReaderBack(port::systemBack)
            }
            "retire" -> cleanup(destroyed = false)
        }
    }

    private fun cleanup(destroyed: Boolean) {
        if (!current) return
        current = false
        setReaderBack(null)
        activity.application.unregisterComponentCallbacks(memory)
        activity.lifecycle.removeObserver(this)
        if (destroyed) port.activityDestroyed() else port.end()
    }

    override fun onDestroy(owner: LifecycleOwner) = cleanup(destroyed = true)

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
