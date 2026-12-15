package io.github.rene.chimera.debug.reader

import android.graphics.Rect
import android.graphics.RectF
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.ViewTreeObserver
import android.webkit.*
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import io.github.rene.chimera.debug.MainActivity
import io.github.rene.chimera.debug.RustWebView
import io.github.rene.chimera.debug.composition.ReaderLayer
import org.json.JSONObject

/** 原生验收控件只发固定的场景指令，不把上行字符串作为 URL、脚本或界面文案。 */
internal class ReaderProbe(
    private val activity: MainActivity,
    private val main: RustWebView,
    private val generation: Int,
    private var released: Int,
    var page: Trail,
    var dark: Boolean,
    private val resources: ReaderResources,
    private val switch: (Trail) -> Unit,
    onRelease: () -> Unit,
) : ViewTreeObserver.OnPreDrawListener {
    private val host = main.parent as FrameLayout
    private val reader = WebView(activity)
    private val channel = resources.channel
    private val ui = Handler(Looper.getMainLooper())
    private var diagnostic = ""
    private var port: WebMessagePort? = null
    private val layer = ReaderLayer(main, reader) {
        reader.destroy()
        released++
        onRelease()
    }
    private val controls = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(0xff1c3140.toInt())
    }
    private val status = TextView(activity).apply {
        textSize = 13f
        setTextColor(0xfff1f5fa.toInt())
        setLines(4)
        setPadding(20, 12, 12, 8)
    }
    private var layoutId = 0L
    private var phase = "主帧加载中"
    private var closed = false
    private var waiting = false
    private var shown = false
    private var unloading = false
    private var ready = false
    private var matched = false
    private var located = false
    private var themeId = 0
    private var acknowledged = 0
    private var clicks = 0
    private var position = false
    private var cancellation = 0
    private val timeout = Runnable { fail("$phase · 超时") }

    init {
        resources.pending = { doc -> ui.post { if (!closed && waiting && !unloading && doc == channel.doc) unload(false) } }
        resources.finished = { doc, code -> ui.post { if (!closed && doc == channel.doc) { cancellation = code; report() } } }
        controls.addView(status)
        var buttons = LinearLayout(activity)
        fun button(label: String, afterRelease: Boolean = false, action: () -> Unit) {
            buttons.addView(Button(activity).apply {
                text = label
                textSize = 13f
                setPadding(0, 0, 0, 0)
                setOnClickListener { if (!closed || afterRelease) action() }
            }, LinearLayout.LayoutParams(0, -2, 1f))
        }
        button("换主题") {
            if (shown && themeId == acknowledged) {
                dark = !dark
                send(withTheme(channel.theme()))
                deadline()
            }
        }
        button("取消在途") { if (shown) load(stall = true) }
        button("取位卸载") { if (shown) unload(true) }
        button("重新加载") { if (channel.attached && !unloading && !waiting) load() }
        button("重建", afterRelease = true) { activity.recreate() }
        button("释放") { release() }
        controls.addView(buttons)
        if (page.options.isNotEmpty()) {
            status.setLines(5)
            buttons = LinearLayout(activity)
            for ((label, next) in page.options) button(label) {
                if (shown) {
                    if (page.book != next.book) switch(next)
                    else { page = next; load() }
                }
            }
            button("Range") {
                if (shown) {
                    val doc = channel.doc
                    val load = channel.load
                    resources.diagnostics { result ->
                        ui.post {
                            if (!closed && shown && channel.doc == doc && channel.load == load) {
                                diagnostic = result
                                report()
                            }
                        }
                    }
                }
            }
            controls.addView(buttons)
        }
        host.addView(controls, FrameLayout.LayoutParams(-1, -2))
        host.viewTreeObserver.addOnPreDrawListener(this)
        report()
        deadline()
        reader.apply {
            isSaveEnabled = false
            isSaveFromParentEnabled = false
            settings.apply {
                allowFileAccess = false
                allowContentAccess = false
                domStorageEnabled = false
                blockNetworkLoads = true
                cacheMode = WebSettings.LOAD_NO_CACHE
                mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                javaScriptCanOpenWindowsAutomatically = false
                setSupportMultipleWindows(true)
                setGeolocationEnabled(false)
                javaScriptEnabled = true
            }
            setDownloadListener { _, _, _, _, _ -> }
            webChromeClient = object : WebChromeClient() {
                override fun onPermissionRequest(request: PermissionRequest) = request.deny()
                override fun onShowFileChooser(view: WebView, reply: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
                    reply.onReceiveValue(null)
                    return true
                }
                override fun onConsoleMessage(message: ConsoleMessage) = true
            }
            webViewClient = Client()
            loadUrl(INDEX)
        }
    }

    private inner class Client : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) =
            request.isForMainFrame || request.method != "GET" || !resources.allowsFrame(request.url.toString())

        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest) =
            resources.respond(request.url.toString(), request.method, request.isForMainFrame,
                request.requestHeaders.entries.firstOrNull { it.key.equals("Range", ignoreCase = true) }?.value)

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (request.isForMainFrame) fail("主帧错误 ${error.errorCode}")
        }

        override fun onPageFinished(view: WebView, url: String) {
            if (closed || view !== reader || port != null) return
            if (url != INDEX || view.url != INDEX) return fail("主帧地址不符")
            phase = "等待 attached"
            report()
            val (local, remote) = view.createWebMessageChannel()
            port = local
            local.setWebMessageCallback(object : WebMessagePort.WebMessageCallback() {
                override fun onMessage(source: WebMessagePort, message: WebMessage) {
                    if (source !== port || closed || view.url != INDEX) return
                    channel.receive(message.data)?.let { receive(it) }
                }
            })
            view.postWebMessage(WebMessage(channel.init(), arrayOf(remote)), Uri.parse(PARENT))
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            fail("渲染进程退出")
            return true
        }
    }

    private fun send(msg: JSONObject) {
        port?.postMessage(WebMessage(msg.toString()))
    }

    private fun withTheme(msg: JSONObject): JSONObject {
        val paper = if (dark) "#222e40" else "#fcf9f2"
        val ink = if (dark) "#eff4fc" else "#213544"
        val link = if (dark) "#8edacc" else "#006b66"
        val css = "html,body{color:$ink;background:$paper} a{color:$link} " +
            (if (page.options.isEmpty()) "" else "body{font-size:24px;padding:24px} a{display:block;padding:12px} ") +
            "mark[data-chimera-hit=current]{background:#ffcf63;color:#352609}"
        return msg.put("background", paper).put("theme", JSONObject()
            .put("css", css).put("remap", JSONObject.NULL).put("requestId", ++themeId))
    }

    private fun deadline() {
        ui.removeCallbacks(timeout)
        ui.postDelayed(timeout, 18000)
    }

    private fun load(stall: Boolean = false) {
        layer.hide(++layoutId)
        shown = false
        ready = false
        matched = false
        located = false
        position = false
        waiting = stall
        diagnostic = ""
        val target = if (stall) page.stallTarget else page.target
        val msg = channel.load(target)
        if (!resources.select(target, channel.doc, stall)) return fail("宿主目标不符")
        if (stall) {
            cancellation = 0
            phase = "等待挂起请求"
        } else {
            phase = "等待 ready"
            val quote = JSONObject().put("exact", page.quote)
            val locator = JSONObject().put("path", page.path).put("quote", quote)
            withTheme(msg).put("reveal", JSONObject().put("requestId", channel.doc)
                .put("locator", locator).put("highlight", true))
        }
        send(msg)
        deadline()
        report()
    }

    private fun unload(capture: Boolean) {
        shown = false
        unloading = true
        position = false
        layer.hide(++layoutId)
        phase = "等待卸载"
        send(channel.unload(capture))
        resources.select(null)
        deadline()
        report()
    }

    private fun receive(msg: JSONObject) {
        when (msg.opt("kind")) {
            "attached" -> load()
            "state" -> when (msg.opt("phase")) {
                "loading" -> if (channel.load > 1) {
                    layer.hide(++layoutId)
                    shown = false
                    ready = false
                    located = false
                    matched = false
                    position = false
                    acknowledged = 0
                    diagnostic = ""
                    if (!resources.reload(channel.load)) return fail("重载换绑失败")
                    phase = "等待重载核对"
                    deadline()
                }
                "ready" -> {
                    matched = ready && msg.opt("match") == (channel.load == 1)
                    if (matched && channel.load > 1) send(channel.confirm())
                    if (!matched) return fail("父页目标不符")
                    phase = "等待主题与定位"
                }
                "shown" -> {
                    val initial = channel.load == 1
                    val valid = if (initial) located && msg.opt("reveal") == "found" && msg.opt("via") == "target"
                        else msg.opt("reveal") == "none" && msg.opt("via") == "confirm"
                    if (!matched || !valid || acknowledged != themeId || unloading) return fail("揭页条件不符")
                    shown = true
                    phase = if (initial) "shown · quote 命中" else "shown · 重载确认"
                    ui.removeCallbacks(timeout)
                }
                "unloaded" -> {
                    if (!unloading) return
                    phase = when {
                        waiting -> "在途页已卸载"
                        position && msg.opt("position") == "captured" -> "卸载 · captured"
                        else -> "卸载 · 未取得位置"
                    }
                    waiting = false
                    unloading = false
                    ui.removeCallbacks(timeout)
                }
                "failed", "degraded" -> fail("父页失败或定位降级")
            }
            "content" -> {
                val content = msg.optJSONObject("message") ?: return
                val payload = content.optJSONObject("payload") ?: return
                when (content.opt("type")) {
                    "ready" -> ready = page.matchesReady(payload)
                    "themeApplied" -> if (payload.opt("requestId") == themeId) {
                        acknowledged = themeId
                        if (shown) ui.removeCallbacks(timeout)
                    }
                    "revealResult" -> located = payload.opt("requestId") == channel.doc &&
                        payload.opt("found") == true && payload.opt("resolvedBy") == "quote"
                    "position" -> position = payload.optJSONObject("locator")?.opt("path") == page.path
                    "navigate" -> if (shown) page.link(payload, channel.prefix)?.let { next ->
                        clicks++
                        page = next
                        load()
                    }
                }
            }
        }
        report()
    }

    override fun onPreDraw(): Boolean {
        if (!closed && controls.isLaidOut && !controls.isLayoutRequested && layer.visibility != View.VISIBLE) {
            if (!layer.pending) {
                val area = Rect(0, 0, main.width, main.height)
                val pageRect = RectF(area).apply { top = (controls.bottom - main.top).toFloat() }
                layer.place(++layoutId, area, RectF(area), pageRect, pageRect)
            }
            layer.confirm(layoutId, shown)
        }
        return true
    }

    private fun report() {
        val query = when (page.query) { null -> "无查询"; "" -> "空查询"; else -> page.query }
        val connection = when { closed -> "端口已关"; channel.attached -> "attached"; else -> "等待端口" }
        status.text = """
            Android #$generation · ${page.book} · WebView ${WebView.getCurrentWebViewPackage()?.versionName} · 释放 $released
            $connection · doc ${channel.doc} / ${channel.load} · $phase · 主题 $acknowledged/$themeId
            ${if (matched) "匹配" else "目标"} $query · 链接 $clicks · 取位 $position · 取消 ${cancellation.takeIf { it != 0 } ?: "—"}
            ${resources.counts()}
        """.trimIndent() + if (diagnostic.isEmpty()) "" else "\n$diagnostic"
        host.invalidate()
    }

    private fun fail(reason: String) {
        if (!closed) release(reason)
    }

    private fun release(reason: String = "已释放") {
        if (closed) return
        closed = true
        ui.removeCallbacksAndMessages(null)
        resources.close()
        port?.close()
        port = null
        layer.destroy()
        phase = reason
        report()
    }

    fun destroy() {
        host.viewTreeObserver.removeOnPreDrawListener(this)
        release()
        host.removeView(controls)
    }
}
