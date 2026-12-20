package io.github.rene.chimera.debug.readerport

import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.view.View
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import io.github.rene.chimera.debug.MainActivity
import io.github.rene.chimera.debug.RustWebView
import io.github.rene.chimera.debug.mobileport.AndroidPort
import io.github.rene.chimera.debug.mobileport.BodyLoader
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.Executor

private fun obj(vararg values: Pair<String, Any?>) = JSONObject().apply {
    for ((key, value) in values) put(key, value ?: JSONObject.NULL)
}

/** 仅在主窗口接收轮询结果后监听系统返回。 */
internal class BackListener(
    private val install: ((() -> Unit)?) -> Unit,
    private val submit: () -> Unit,
) {
    private var listening = false

    fun polled() {
        if (!listening) install(submit)
        listening = true
    }

    fun disconnect() {
        listening = false
        install(null)
    }
}

/** 专用包的主窗口替身。只选择固定目标，显示计数。不回显地址、凭证、异常或上行原文。 */
internal class Probe(
    private val activity: MainActivity,
    private val main: RustWebView,
    private val owner: Long,
    private val joined: Int,
    private val worker: Executor,
) {
    private val ui = Handler(Looper.getMainLooper())
    private val host = main.parent as FrameLayout
    private val panel = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(0xff193343.toInt())
    }
    private val status = TextView(activity).apply {
        textSize = 14f
        setLines(4)
        setTextColor(0xffecf5fb.toInt())
        setPadding(24, 12, 12, 8)
    }
    private val port = AndroidPort(owner, main, ::system)
    private val back = BackListener(activity::setReaderBack, port::systemBack)
    private var credentials: JSONObject? = null
    private var current: JSONObject? = null
    private var seq = 0
    private var up = 0
    private var theme = 0
    private var webChunks = 0
    private var acknowledged = 0
    private var visible = false
    private var shown = false
    private var phase = "准备 A 层样本"
    private var check = ""
    private var system = ""
    private var stopping = false
    private var paused = false
    private var backProbe = false
    private var focused = true
    private var previous: BodyLoader? = null
    private val replies = ArrayDeque<JSONObject>()
    private val resize = View.OnLayoutChangeListener { _, _, _, _, _, _, _, _, _ ->
        if (shown && focused) layout(true)
    }
    private val poll = object : Runnable {
        override fun run() {
            if (stopping) return
            if (!paused) {
                val raw = request(4, obj("reply" to replies.removeFirstOrNull())) ?: return fail()
                val batch = JSONArray(raw)
                for (i in 0 until batch.length()) receive(batch.getJSONObject(i))
                back.polled()
                if (backProbe) {
                    backProbe = false
                    system = "轮询已恢复"
                    report()
                }
            }
            ui.postDelayed(this, 40)
        }
    }

    fun start() {
        panel.addView(status)
        val buttons = LinearLayout(activity)
        fun button(label: String, action: () -> Unit) {
            buttons.addView(Button(activity).apply {
                text = label
                textSize = 12f
                setPadding(0, 0, 0, 0)
                setOnClickListener { if (!stopping && credentials != null) action() }
            }, LinearLayout.LayoutParams(0, -2, 1f))
        }
        button("换页") { if (visible) load() }
        button("Range") { if (visible) range() }
        button("取消流") { if (visible) cancel() }
        button("取位卸载") { if (visible) unload() }
        button("重挂") { if (current == null && port.loader() == null) mount() }
        button("停轮询") {
            // 正文可见时手动恢复，便于在真实系统返回超时后检查下一次手势。
            if (backProbe) {
                paused = false
            } else if (!paused && visible) {
                backProbe = true
                paused = true
                system = "暂停中，再按恢复"
                report()
            } else if (!paused) {
                paused = true
                system = "等待 tick"
                port.saveState()
                ui.postDelayed({ paused = false }, 1600)
            }
        }
        button("重建") { activity.recreate() }
        panel.addView(buttons)
        host.addView(panel, FrameLayout.LayoutParams(-1, -2))
        report()
        val app = activity.application
        worker.execute {
            val prepared = try {
                app.packageName == "io.github.rene.chimera.debug.readerport" &&
                    RuntimeFixture.register(app) && RuntimeFixture.prepare(app, owner)
            } catch (_: LinkageError) { false }
            ui.post {
                if (stopping) return@post
                val raw = if (prepared) RuntimeFixture.start(owner, port) else null
                if (raw == null) return@post fail()
                credentials = JSONObject(raw)
                port.begin()
                main.addOnLayoutChangeListener(resize)
                ui.post(poll)
                mount()
            }
        }
    }

    private fun report() {
        val doc = current?.optInt("doc") ?: 0
        val load = current?.optInt("load") ?: 0
        status.text = "Runtime · 窗口 $owner · join $joined · $phase\n" +
            "doc $doc / load $load · 上行 $up · 主题 $acknowledged/$theme · 首次显示 $webChunks 段\n" +
            "$check\n系统 $system · ${if (visible) "可见布局确认" else "隐藏"}"
    }

    private fun fail() {
        phase = "验收失败"
        report()
    }

    private fun page(chapter: Boolean): JSONObject {
        val locator = obj("book" to credentials?.getString("book"),
            "path" to if (chapter) "/chapter.htm" else "/index.htm",
            "quote" to obj("prefix" to "", "exact" to if (chapter) "End of the chapter." else "Anchors", "suffix" to ""))
        val css = "body{color:#203544;font-size:24px;padding:24px} a{display:block;padding:12px;color:#006b66}" +
            "mark[data-chimera-hit=current]{background:#ffcf63;color:#352609}"
        return obj("locator" to locator, "query" to if (chapter) "a=+%2B&b=%2523" else null,
            "theme" to obj("requestId" to ++theme, "css" to css, "remap" to null),
            "background" to "#fcf9f2", "reveal" to obj("requestId" to theme, "highlight" to true))
    }

    private fun request(kind: Int, input: JSONObject) = RuntimeFixture.request(owner, kind, input.toString())

    private fun waitFor(result: (JSONObject) -> Unit) {
        worker.execute {
            val value = RuntimeFixture.await_result(owner)
            ui.post {
                if (!stopping) {
                    if (value == null) fail() else result(JSONObject(value))
                }
            }
        }
    }

    private fun mount() {
        seq = 0
        up = 0
        theme = 0
        acknowledged = 0
        phase = "等待 attached"
        if (request(1, obj("session" to credentials?.getString("session"), "page" to page(false))) == null)
            return fail()
        report()
        waitFor {
            phase = "attached"
            current = it
            layout(false)
        }
    }

    private fun update(change: JSONObject) {
        val raw = request(3, obj("current" to current, "seq" to ++seq, "change" to change)) ?: return fail()
        current = JSONObject(raw)
    }

    private fun layout(show: Boolean) {
        visible = false
        val pixels = Rect()
        if (!main.getLocalVisibleRect(pixels) || panel.height <= 0) return fail()
        val full = obj("x" to 0, "y" to 0, "width" to pixels.width(), "height" to pixels.height())
        val top = (panel.bottom - main.top - pixels.top).coerceAtLeast(0)
        if (top >= pixels.height()) return fail()
        val page = obj("x" to 0, "y" to top, "width" to pixels.width(), "height" to pixels.height() - top)
        update(obj("kind" to "layout", "layout" to obj("viewport" to full, "rect" to page,
            "overlays" to JSONArray(), "visible" to show)))
        report()
    }

    private fun load() {
        shown = false
        visible = false
        previous = port.loader()
        phase = "换绑"
        update(obj("kind" to "load", "page" to page(theme % 2 == 1)))
        layout(false)
    }

    private fun receive(event: JSONObject) {
        val kind = event.getString("kind")
        if (kind == "back" || kind == "save") {
            val reply = obj("kind" to kind, "id" to event.getString("id"))
            if (kind == "back") reply.put("handled", current != null) else reply.put("saved", false)
            if (replies.none { it.getString("id") == reply.getString("id") }) replies.addLast(reply)
            return
        }
        val id = event.getJSONObject("current")
        val active = current ?: return
        if (id.getString("bind") != active.getString("bind") || id.getInt("doc") != active.getInt("doc")) return
        if (kind == "closed") {
            current = null
            shown = false
            visible = false
            return fail()
        }
        if (kind == "layout") {
            if (event.getInt("seq") == seq) {
                visible = event.getBoolean("visible")
                if (visible) phase = "shown"
            }
        } else {
            val original = event.getInt("seq")
            if (original <= up) return fail()
            up = original
            if (kind == "state") {
                val state = event.getJSONObject("state")
                phase = state.getString("phase")
                when (phase) {
                    "loading" -> { current = id; shown = false; visible = false }
                    "ready" -> if (!state.getBoolean("match")) update(obj("kind" to "confirm"))
                    "shown" -> {
                        webChunks = port.loader()?.count() ?: 0
                        shown = true
                        if (focused) layout(true)
                    }
                    "degraded" -> return fail()
                }
            } else {
                val msg = event.getJSONObject("message")
                val payload = msg.getJSONObject("payload")
                when (msg.getString("type")) {
                    "themeApplied" -> acknowledged = payload.getInt("requestId")
                    "navigate" -> if (visible && payload.opt("newTab") == false &&
                        payload.opt("href") == port.loader()?.prefix + "chapter.htm#after-image") load()
                }
            }
        }
        report()
    }

    private fun unload() {
        visible = false
        shown = false
        phase = "等待卸载"
        if (request(2, obj("current" to current, "capture" to true)) == null) return fail()
        waitFor {
            current = null
            phase = it.getString("position")
            if (port.loader() != null) return@waitFor fail()
            report()
        }
    }

    private fun range() {
        val source = port.loader() ?: return
        worker.execute {
            val ok = runCatching {
                val url = source.prefix + "tall.png"
                val get = source.request(url, "GET", "bytes=7-789")
                check(get.statusCode == 206 && get.responseHeaders["content-range"] == "bytes 7-789/2427")
                val digest = MessageDigest.getInstance("SHA-256")
                val buffer = ByteArray(193)
                var reads = 0
                get.data.use { stream ->
                    while (true) {
                        val n = stream.read(buffer)
                        if (n == -1) break
                        digest.update(buffer, 0, n)
                        ++reads
                    }
                }
                check(reads == 5 && digest.digest().joinToString("") { "%02x".format(it) } ==
                    "12551e94a6d01867878f6ba1c5d22bacdf585af823cf7131397027e5929d4721")
                val head = source.request(url, "HEAD", "bytes=7-789")
                head.data.use { check(head.statusCode == 206 && head.responseHeaders == get.responseHeaders && it.read() == -1) }
                val bad = source.request(url, "GET", "bytes=9-2")
                bad.data.use { check(bad.statusCode == 416 && it.read() == -1) }
            }.isSuccess
            ui.post {
                if (!stopping && source === port.loader()) {
                    check = if (ok) "Range 206 · 5 段 / 783 B · SHA-256 ✓ · HEAD 206 · 416" else "Range 失败"
                    report()
                }
            }
        }
    }

    private fun cancel() {
        val source = port.loader() ?: return
        worker.execute {
            val url = source.prefix + "tall.png"
            val stream = source.request(url, "GET", null).data
            val opened = runCatching { stream.read(ByteArray(64)) == 64 }.getOrDefault(false)
            ui.post {
                if (stopping || source !== port.loader() || !visible) {
                    stream.close()
                    return@post
                }
                load()
                // 人工迟到的旧加载回调走正常 JNI。新文档必须仍能完成显示。
                port.lost(source.key)
                worker.execute {
                    val interrupted = try { stream.use { it.read() }; false } catch (_: IOException) { true }
                    val denied = source.request(url, "GET", null).statusCode == 403 &&
                        port.submit(source.key, Long.MAX_VALUE, "GET", url, null) == 403
                    ui.post {
                        if (!stopping && source === previous) {
                            check = if (opened && interrupted && denied) "旧流 64 B → 中断 · 旧 JNI 403 · 迟到 lost" else "撤销失败"
                            report()
                        }
                    }
                }
            }
        }
    }

    private fun system(result: String) {
        system = if (result == "unsaved" && paused) "独立 tick 超时" else result
        if (result == "defaultBack") {
            back.disconnect()
            activity.onBackPressedDispatcher.onBackPressed()
        } else if (result == "disconnected") back.disconnect()
        report()
    }

    fun save() {
        if (credentials != null && !stopping) port.saveState()
    }

    fun focus(value: Boolean) {
        focused = value
        if (credentials == null || stopping) return
        port.focusChanged(value)
        if (!value) visible = false else if (shown) layout(true)
    }

    fun stop(done: (Boolean) -> Unit) {
        stopping = true
        ui.removeCallbacks(poll)
        main.removeOnLayoutChangeListener(resize)
        back.disconnect()
        host.removeView(panel)
        if (credentials == null) return done(false)
        fun retire() {
            if (!RuntimeFixture.stop(owner)) {
                ui.postDelayed({ retire() }, 100)
                return
            }
            port.end()
            worker.execute { done(RuntimeFixture.await_result(owner) == "true") }
        }
        retire()
    }
}
