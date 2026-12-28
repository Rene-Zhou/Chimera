package io.github.rene.chimera.debug.mobileport

import android.app.Application
import android.content.ComponentCallbacks
import android.content.ComponentCallbacks2
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.activity.ComponentActivity
import androidx.lifecycle.LifecycleRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadow.api.Shadow

/** 替换 JNI 和 Robolectric 不提供的 WebView 文档开始/代理 API，保留实际的端口状态和内存压力分级。 */
@Implements(AndroidPort::class, isInAndroidSdk = false)
class TrimShadow {
    val owners = mutableListOf<Long>()
    val destroyed = mutableListOf<Long>()
    @Implementation fun trim_memory(owner: Long) { owners.add(owner) }
    @Implementation fun activity_destroyed(owner: Long) { destroyed.add(owner) }
    @Implementation fun focus(owner: Long, focused: Boolean) = Unit
    @Implementation fun save(owner: Long) = Unit
    @Implementation fun clock(owner: Long) = Unit
    @Implementation fun secure(reader: WebView, offline: String, ready: Runnable) = ready.run()
}

class MemoryApplication : Application() {
    internal val callbacks = mutableListOf<ReaderMemoryCallbacks>()
    var removals = 0
    override fun registerComponentCallbacks(callback: ComponentCallbacks) {
        super.registerComponentCallbacks(callback)
        if (callback is ReaderMemoryCallbacks) callbacks.add(callback)
    }
    override fun unregisterComponentCallbacks(callback: ComponentCallbacks) {
        if (callback is ReaderMemoryCallbacks) {
            removals++
            callbacks.remove(callback)
        }
        super.unregisterComponentCallbacks(callback)
    }
}

@Suppress("DEPRECATION")
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29, 35], shadows = [TrimShadow::class])
class ReaderMemoryTest {
    @Test @Config(application = MemoryApplication::class)
    fun destructionAndRetirementReleaseTheSameCallbacksOnceInEitherOrder() {
        val app = RuntimeEnvironment.getApplication() as MemoryApplication
        for (destroyFirst in listOf(true, false)) {
            val controller = Robolectric.buildActivity(ComponentActivity::class.java).setup()
            val activity = controller.get()
            val main = WebView(activity)
            activity.setContentView(main)
            val lifecycle = activity.lifecycle as LifecycleRegistry
            val observers = lifecycle.observerCount
            val removals = app.removals
            val back = mutableListOf<Boolean>()
            val flow = ReadingFlow(activity, main, 73L) { back.add(it != null) }
            flow.start()
            flow.system("listening")
            val memory = app.callbacks.single()
            memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW)
            assertEquals(observers + 1, lifecycle.observerCount)
            if (!destroyFirst) {
                flow.system("retire")
                assertEquals(observers, lifecycle.observerCount)
            }
            controller.pause().stop().destroy()
            assertEquals(0, app.callbacks.size)
            assertEquals(listOf(true, false), back)
            flow.onDestroy(activity)
            flow.system("retire")
            flow.system("listening")
            memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
            flow.port.trimMemory()
            assertEquals(listOf(73L), Shadow.extract<TrimShadow>(flow.port).owners)
            assertEquals(if (destroyFirst) listOf(73L) else emptyList(), Shadow.extract<TrimShadow>(flow.port).destroyed)
            assertEquals(removals + 1, app.removals)
            assertEquals(listOf(true, false), back)
        }
    }

    @Test fun destructionRemovesPreflightOrActiveViewAndRejectsLateCommands() {
        val deliver = AndroidPort::class.java.getDeclaredMethod("deliver", LongArray::class.java, String::class.java)
            .apply { isAccessible = true }
        val init = """{"kind":"init","prefix":"http://chm.localhost/synthetic/","text":"{}"}"""
        var old: AndroidPort? = null
        for (instance in 0L..1L) {
            val owner = 81L + instance
            val controller = Robolectric.buildActivity(ComponentActivity::class.java).setup()
            val activity = controller.get()
            val main = WebView(activity)
            activity.setContentView(main)
            val host = main.parent as ViewGroup
            val initial = host.childCount
            val flow = ReadingFlow(activity, main, owner) {}
            flow.start()
            val port = flow.port
            val key = longArrayOf(owner, 1, instance, 1, 1)
            assertFalse(deliver.invoke(port, key, init) as Boolean)
            val secured = org.json.JSONObject(init).put("offline", "void 0").toString()
            assertTrue(deliver.invoke(port, key, secured) as Boolean)
            old?.activityDestroyed()
            assertEquals(initial + 1, host.childCount)
            assertTrue(Shadow.extract<TrimShadow>(port).destroyed.isEmpty())
            controller.pause().stop().destroy()
            assertEquals(initial, host.childCount)
            assertNull(port.loader())
            assertFalse(deliver.invoke(port, key, init) as Boolean)
            port.activityDestroyed()
            assertEquals(listOf(owner), Shadow.extract<TrimShadow>(port).destroyed)
            old = port
        }
    }

    @Test fun onlyRunningOwnerReceivesPressureFromRunningLowUpwards() {
        val port = AndroidPort(42L, View(RuntimeEnvironment.getApplication())) {}
        val calls = Shadow.extract<TrimShadow>(port).owners
        val memory = ReaderMemoryCallbacks(port)
        memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
        port.begin()
        try {
            memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE)
            assertEquals(emptyList<Long>(), calls)
            memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW)
            memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
            memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_BACKGROUND)
            memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
        } finally {
            port.end()
        }
        memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
        assertEquals(List(4) { 42L }, calls)
    }
}
