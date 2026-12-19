package io.github.rene.chimera.debug.mobileport

import android.content.ComponentCallbacks2
import android.view.View
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadow.api.Shadow

/** 只替换 JNI，保留实际的端口状态和内存压力分级。 */
@Implements(AndroidPort::class, isInAndroidSdk = false)
class TrimShadow {
    val owners = mutableListOf<Long>()
    @Implementation fun trim_memory(owner: Long) { owners.add(owner) }
}

@Suppress("DEPRECATION")
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29, 35], shadows = [TrimShadow::class])
class ReaderMemoryTest {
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
