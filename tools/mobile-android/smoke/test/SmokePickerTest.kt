package io.github.rene.chimera.debug

import android.app.Activity
import android.content.Intent
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SmokePickerTest {
    @Test fun hostRegisteredLastDoesNotStealSmokeResultOrLoseItsOwn() {
        val controller = Robolectric.buildActivity(ComponentActivity::class.java).create()
        val activity = controller.get()
        val results = mutableListOf<BookSelection?>()
        val pick = activity.registerSmokePicker { results.add(it) }
        var hostResults = 0
        val host = activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
            hostResults++
        }
        controller.start().resume()
        val intent = BookSelection.pickerIntent().setData(Uri.parse("content://chimera.fixture/book"))
        pick()
        val smokeRequest = shadowOf(activity).nextStartedActivityForResult
        assertEquals(Intent.ACTION_OPEN_DOCUMENT, smokeRequest.intent.action)
        host.launch(BookSelection.pickerIntent())
        val hostRequest = shadowOf(activity).nextStartedActivityForResult
        val registry = activity.activityResultRegistry
        assertNotEquals(hostRequest.requestCode, smokeRequest.requestCode)
        assertTrue(registry.dispatchResult(smokeRequest.requestCode, Activity.RESULT_OK, intent))
        assertEquals(intent.data, results.single()?.uri)
        assertTrue(results.single()!!.persistable)
        assertEquals(0, hostResults)
        assertTrue(registry.dispatchResult(hostRequest.requestCode, Activity.RESULT_OK, intent))
        assertEquals(1, hostResults)
        assertEquals(1, results.size)
    }

    @Test fun cancellationAndMissingGrantAllowRetry() {
        val controller = Robolectric.buildActivity(ComponentActivity::class.java).create()
        val activity = controller.get()
        val results = mutableListOf<BookSelection?>()
        val pick = activity.registerSmokePicker { results.add(it) }
        controller.start().resume()
        val uri = Uri.parse("content://chimera.fixture/book")
        fun deliver(code: Int, data: Intent) {
            pick()
            val request = shadowOf(activity).nextStartedActivityForResult
            assertTrue(activity.activityResultRegistry.dispatchResult(request.requestCode, code, data))
        }
        deliver(Activity.RESULT_CANCELED, BookSelection.pickerIntent().setData(uri))
        deliver(Activity.RESULT_OK, Intent().setData(uri))
        deliver(Activity.RESULT_OK, BookSelection.pickerIntent().setData(uri))
        assertEquals(listOf(null, null, uri), results.map { it?.uri })
    }
}
