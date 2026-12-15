package io.github.rene.chimera.debug.mobileport

import android.content.pm.ApplicationInfo
import android.os.Looper
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.annotation.Keep
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import io.github.rene.chimera.debug.MainActivity

/** 独立联调构建。只接入原主窗口的生命周期，所有书籍操作仍由应用界面发起。 */
@Keep
internal class ReadingFlow(
    private val activity: MainActivity,
    private val main: WebView,
    owner: Long,
) : DefaultLifecycleObserver {
    private var current = true
    val port = AndroidPort(owner, main, ::system)

    init {
        check(Looper.myLooper() == Looper.getMainLooper() &&
            activity.packageName == "io.github.rene.chimera.debug.readingflow" &&
            activity.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0 &&
            main.parent is FrameLayout && main.isAttachedToWindow)
    }

    fun start() {
        port.begin()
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
