package io.github.rene.chimera.debug

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.View
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.ViewModel

/** 仅在原生层传递选择结果，不把 URI 放入 WebView 或书库。 */
internal class BookSelection private constructor(val uri: Uri, val persistable: Boolean) {
    companion object {
        fun pickerIntent() = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*" // 部分提供方只识别为 application/octet-stream。
            putExtra(Intent.EXTRA_LOCAL_ONLY, true)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
        }

        fun picked(result: Intent?) = result?.let { from(it, true) }

        fun viewed(intent: Intent, enabled: Boolean): BookSelection? {
            if (!enabled || intent.action != Intent.ACTION_VIEW ||
                intent.type != "application/vnd.ms-htmlhelp" ||
                intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
            ) return null
            return from(intent, false)
        }

        private fun from(intent: Intent, picker: Boolean): BookSelection? {
            if (intent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION == 0) return null
            val uri = intent.data ?: return null
            if (uri.scheme != "content" || uri.authority.isNullOrBlank() || uri.toString().length > 16384) return null
            return BookSelection(uri, picker && intent.flags and Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION != 0)
        }
    }
}

/** 配置重建时保留未消费的选择，不将临时授权写入实例快照。 */
internal class BookInbox : ViewModel() {
    var picking = false
    var resultReady = false
    var result: BookSelection? = null
    var view: BookSelection? = null
}

/** 单任务入口。仅在可信宿主完成绑定后转交返回操作。 */
class MainActivity : TauriActivity() {
    private val inbox: BookInbox by viewModels()
    private var onBack: (() -> Unit)? = null
    private var onSave: (() -> Unit)? = null
    private var onPicked: (() -> Unit)? = null
    private var onView: (() -> Unit)? = null
    private val back = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() { onBack?.invoke() }
    }
    private val picker = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        inbox.picking = false
        inbox.result = if (it.resultCode == RESULT_OK) BookSelection.picked(it.data) else null
        inbox.resultReady = true
        onPicked?.invoke()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        val incoming = intent
        if (incoming.action == Intent.ACTION_VIEW) setIntent(Intent(Intent.ACTION_MAIN))
        super.onCreate(savedInstanceState)
        // Tauri 将 WebView 挂在系统内容容器内。折叠、分屏和键盘变化时重新计算安全区域。
        val content = findViewById<View>(android.R.id.content)
        ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
            val safe = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or
                    WindowInsetsCompat.Type.ime()
            )
            view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
            WindowInsetsCompat.CONSUMED
        }
        ViewCompat.requestApplyInsets(content)
        onBackPressedDispatcher.addCallback(this, back)
        if (savedInstanceState == null) acceptView(incoming)
    }

    override fun onNewIntent(intent: Intent) {
        if (intent.action == Intent.ACTION_VIEW) {
            super.onNewIntent(Intent(Intent.ACTION_MAIN))
            acceptView(intent)
        } else {
            super.onNewIntent(intent)
        }
    }

    private fun acceptView(intent: Intent) {
        val selection = BookSelection.viewed(intent, BuildConfig.ACCEPT_VIEW) ?: return
        inbox.view = selection
        onView?.invoke()
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        // Wry 保留 Activity 标识。书页历史及凭证不进入 Android 的视图快照。
        webView.isSaveEnabled = false
        webView.isSaveFromParentEnabled = false
    }

    override fun onStop() {
        onSave?.invoke()
        super.onStop()
    }

    /** 只允许受信任的宿主在主线程调用。回调仅投递通知，不在这里做文件 I/O。 */
    @JvmName("bindHost")
    internal fun bindHost(picked: () -> Unit, view: () -> Unit, save: () -> Unit) {
        onPicked = picked
        onView = view
        onSave = save
        if (inbox.resultReady) picked()
        if (inbox.view != null) view()
    }

    /** 主界面没有可退回的阅读历史或导航层时传 null，交还系统。 */
    @JvmName("setReaderBack")
    internal fun setReaderBack(handler: (() -> Unit)?) {
        onBack = handler
        back.isEnabled = handler != null
    }

    /** 发起一次系统选择，已有选择在途时拒绝重复请求。 */
    @JvmName("pick")
    internal fun pick(): Boolean {
        if (inbox.picking || inbox.resultReady) return false
        inbox.picking = true
        try {
            picker.launch(BookSelection.pickerIntent())
        } catch (error: RuntimeException) {
            inbox.picking = false
            throw error
        }
        return true
    }

    /** 消费一次选择结果，取消时返回 null。 */
    @JvmName("consumePicked")
    internal fun consumePicked(): BookSelection? = inbox.result.also {
        inbox.resultReady = false
        inbox.result = null
    }

    /** 消费最新的外部请求，必须由宿主确认后再导入。 */
    @JvmName("consumeView")
    internal fun consumeView(): BookSelection? = inbox.view.also { inbox.view = null }
}
