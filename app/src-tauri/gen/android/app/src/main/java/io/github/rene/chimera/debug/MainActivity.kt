package io.github.rene.chimera.debug

import android.app.AlertDialog
import android.content.DialogInterface
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.View
import android.webkit.WebView
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ViewModel

/** 仅在原生层传递选择结果，不把 URI 放入 WebView 或书库。 */
@androidx.annotation.Keep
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
        private set

    fun receive(intent: Intent, enabled: Boolean, restored: Boolean) {
        // 确认框始终对应原来的请求。第二个 Intent 不能替换用户即将确认的对象。
        if (!restored && view == null) view = BookSelection.viewed(intent, enabled)
    }

    fun consume(selection: BookSelection): Boolean {
        if (view !== selection) return false
        view = null
        return true
    }
}

/** 只在当前前台窗口确认。暂停销毁旧窗口，配置重建后从 ViewModel 重新询问。 */
internal class ViewConfirmation(
    private val activity: ComponentActivity,
    private val inbox: BookInbox,
    private val confirmed: (BookSelection) -> Unit,
) : DefaultLifecycleObserver {
    private var dialog: AlertDialog? = null

    init {
        activity.lifecycle.addObserver(this)
    }

    override fun onResume(owner: LifecycleOwner) = showIfReady()

    override fun onPause(owner: LifecycleOwner) {
        val old = dialog
        dialog = null
        // cancel() 立即关窗，但 Android 可能稍后才派发取消回调。
        if (old != null && !old.isShowing) inbox.view?.let(inbox::consume)
        old?.dismiss()
    }

    fun showIfReady() {
        val selection = inbox.view ?: return
        if (dialog != null || activity.isFinishing || activity.isDestroyed ||
            !activity.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)
        ) return

        fun finish(source: DialogInterface, accept: Boolean) {
            if (dialog !== source || activity.isFinishing || activity.isDestroyed) return
            dialog = null
            if (inbox.consume(selection) && accept) confirmed(selection)
        }
        val alert = AlertDialog.Builder(activity)
            .setTitle(R.string.external_book_title)
            .setMessage(R.string.external_book_message)
            .setPositiveButton(R.string.external_book_accept) { source, _ -> finish(source, true) }
            .setNegativeButton(android.R.string.cancel) { source, _ -> finish(source, false) }
            .setOnCancelListener { source -> finish(source, false) }
            .create()
        dialog = alert
        alert.show()
    }
}

/** 单任务入口。仅在可信宿主完成绑定后转交返回操作。 */
class MainActivity : TauriActivity() {
    private var lanPermission: java.util.concurrent.CompletableFuture<Boolean>? = null
    private val lan = registerForActivityResult(ActivityResultContracts.RequestPermission()) {
        lanPermission?.complete(it)
        lanPermission = null
    }

    // 只在显式发送至局域网时由后台 JNI 调用，回环无需授权。
    internal fun ensureLocalNetwork() {
        val permission = "android.permission.ACCESS_LOCAL_NETWORK"
        if (android.os.Build.VERSION.SDK_INT < 37 ||
            checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED) return
        val result = java.util.concurrent.CompletableFuture<Boolean>()
        runOnUiThread {
            if (isFinishing || isDestroyed || lanPermission != null) {
                result.complete(false)
            } else {
                lanPermission = result
                try {
                    lan.launch(permission)
                } catch (_: Exception) {
                    lanPermission = null
                    result.complete(false)
                }
            }
        }
        check(result.get(60, java.util.concurrent.TimeUnit.SECONDS))
    }

    private val inbox: BookInbox by viewModels()
    private var onBack: (() -> Unit)? = null
    private var onSave: (() -> Unit)? = null
    private var onPicked: (() -> Unit)? = null
    private var confirmation: ViewConfirmation? = null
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
        acceptView(incoming, restored = savedInstanceState != null)
    }

    override fun onNewIntent(intent: Intent) {
        if (intent.action == Intent.ACTION_VIEW) {
            super.onNewIntent(Intent(Intent.ACTION_MAIN))
            acceptView(intent)
        } else {
            super.onNewIntent(intent)
        }
    }

    private fun acceptView(intent: Intent, restored: Boolean = false) {
        inbox.receive(intent, BuildConfig.ACCEPT_VIEW, restored)
        confirmation?.showIfReady()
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
    internal fun bindHost(picked: () -> Unit, view: (BookSelection) -> Unit, save: () -> Unit) {
        onPicked = picked
        if (BuildConfig.ACCEPT_VIEW) confirmation = ViewConfirmation(this, inbox, view)
        onSave = save
        if (inbox.resultReady) picked()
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
}
