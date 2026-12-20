package io.github.rene.chimera.debug.reader

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReaderChannelTest {
    private val channel = ReaderChannel()
    private val init = JSONObject(channel.init())
    private var seq = 0

    private fun event(kind: String, load: Any?, phase: String? = null, doc: Int = 1) =
        JSONObject().put("r", 1).put("bind", init.getString("bind")).put("seq", ++seq)
            .put("doc", doc).put("kind", kind).put("load", load).put("phase", phase)

    private fun attach() {
        assertNotNull(channel.receive(event("attached", null).put("bridge", 1).toString()))
        channel.load("index.htm")
        assertNotNull(channel.receive(event("state", null, "loading").toString()))
    }

    @Test fun onlyNextLoadingAdvancesAndOldReceiptsAreDropped() {
        attach()
        assertNull(channel.receive(event("state", 3, "loading").toString()))
        assertNull(channel.receive(event("state", "2", "loading").toString()))
        assertNull(channel.receive(event("content", 2).toString()))
        assertNull(channel.receive(event("state", 2, "shown").toString()))
        assertNotNull(channel.receive(event("state", 2, "loading").toString()))
        assertNull(channel.receive(event("state", 2, "loading").toString()))
        for (phase in listOf("ready", "shown", "failed", "unloaded")) {
            assertNull(channel.receive(event("state", 1, phase).toString()))
            assertNull(channel.receive(event("state", null, phase).toString()))
        }
        for (type in listOf("themeApplied", "revealResult", "position", "navigate")) {
            assertNull(channel.receive(event("content", 1).put("message", JSONObject().put("type", type)).toString()))
        }
        assertNotNull(channel.receive(event("content", 2).toString()))
        assertEquals(2, channel.confirm().getInt("load"))
        assertNotNull(channel.receive(event("state", 3, "loading").toString()))
        assertEquals(3, channel.load)
        channel.load("index.htm?")
        assertEquals(1, channel.load)
        assertNull(channel.receive(event("state", 4, "loading").toString()))
        assertNotNull(channel.receive(event("content", 1, doc = 2).toString()))
    }

    @Test fun staleBindingAndSequenceCannotAdvanceReload() {
        attach()
        val bad = event("state", 2, "loading")
        assertNull(channel.receive(bad.put("seq", 1).toString()))
        assertNull(channel.receive(bad.put("seq", 5).put("bind", "other").toString()))
        assertEquals(1, channel.load)
        assertNull(channel.receive(event("state", null, "loading").toString()))
        assertNotNull(channel.receive(event("state", 2, "loading").toString()))
        channel.unload(false)
        assertNull(channel.receive(event("state", 3, "loading").toString()))
        assertEquals(2, channel.load)
        assertNull(channel.receive(event("state", 2, "unloaded").toString()))
        assertNotNull(channel.receive(event("state", 3, "unloaded").toString()))
        assertNull(channel.receive(event("content", 2).toString()))
    }

    @Test fun reloadDuringCaptureOnlyAdvancesTheUnloadReceipt() {
        attach()
        channel.unload(true)
        val position = JSONObject().put("type", "position")
        assertNull(channel.receive(event("state", 3, "loading").toString()))
        assertNull(channel.receive(event("state", 2, "unloaded").toString()))
        assertNull(channel.receive(event("state", 2, "loading").toString()))
        assertEquals(1, channel.load)
        for (load in 1..2) {
            assertNull(channel.receive(event("content", load).put("message", position).toString()))
            assertNull(channel.receive(event("state", load, "shown").toString()))
        }
        assertNull(channel.receive(event("state", 1, "unloaded").toString()))
        assertNotNull(channel.receive(event("state", 2, "unloaded").toString()))
        assertNull(channel.receive(event("state", 2, "unloaded").toString()))
        channel.load("index.htm")
        assertNotNull(channel.receive(event("state", null, "loading", doc = 2).toString()))
        channel.unload(true)
        assertNotNull(channel.receive(event("content", 1, doc = 2).put("message", position).toString()))
        assertNotNull(channel.receive(event("state", 1, "unloaded", doc = 2).toString()))
    }
}
