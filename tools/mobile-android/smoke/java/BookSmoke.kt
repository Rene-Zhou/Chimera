package io.github.rene.chimera.debug

import android.app.Activity
import android.app.Application
import android.content.ContentValues
import android.net.Uri
import android.os.Bundle
import android.provider.MediaStore
import android.system.Os
import android.util.Log
import android.view.Gravity
import android.widget.Button
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import java.io.File
import java.util.concurrent.Executors

/** 与宿主共用选择与授权规则，结果由独立的键接收，随 Activity 销毁自动解绑。 */
internal fun ComponentActivity.registerSmokePicker(receive: (BookSelection?) -> Unit): () -> Unit {
    val picker = activityResultRegistry.register(
        "chimera.saf.smoke", this, ActivityResultContracts.StartActivityForResult()
    ) {
        receive(if (it.resultCode == Activity.RESULT_OK) BookSelection.picked(it.data) else null)
    }
    return { picker.launch(BookSelection.pickerIntent()) }
}

/** 仅显式启用的调试验收包使用，设备须为独占的测试模拟器。 */
class BookSmoke : Application(), Application.ActivityLifecycleCallbacks {
    private val worker = Executors.newSingleThreadExecutor()
    private val sample by lazy { assets.open("basic-utf8.chm").use { it.readBytes() } }
    private val root by lazy { File(noBackupFilesDir, "smoke") }
    private var published: Uri? = null
    private var busy = false
    private var committed: Pair<String, Uri>? = null

    override fun onCreate() {
        super.onCreate()
        registerActivityLifecycleCallbacks(this)
    }

    override fun onActivityPostCreated(activity: Activity, state: Bundle?) {
        if (activity !is MainActivity) return
        val button = Button(activity).apply {
            text = "Chimera SAF"
            isEnabled = !busy
        }
        fun ready(message: String) = activity.runOnUiThread {
            busy = false
            button.text = message
            button.isEnabled = true
        }
        fun fail(error: Exception) {
            Log.e("ChimeraSAF", "FAIL ${error.javaClass.simpleName}")
            if (published != null) cleanup()
            ready("Chimera SAF FAIL")
        }
        fun runCheck(block: () -> Unit) = worker.execute {
            try {
                block()
            } catch (error: Exception) {
                fail(error)
            }
        }

        // 此时注册表已恢复，尚未 STARTED。不能覆盖 AndroidFileHost 的 bindHost。
        val pick = activity.registerSmokePicker { selection ->
            if (!busy) return@registerSmokePicker
            runCheck {
                if (selection == null) {
                    cleanup()
                    ready("Chimera SAF")
                    return@runCheck
                }
                // 验证的是本轮新获取和释放的读取权，不借用书库已有授权。
                check(selection.persistable && !hasReadGrant(selection.uri))
                val id = AndroidBookFiles(contentResolver, root).use { files ->
                    val handle = files.stage(selection)
                    try {
                        verify(files, handle, selection.uri)
                        files.commit(handle)
                    } finally {
                        files.discard(handle)
                    }
                    handle
                }
                Log.i("ChimeraSAF", "PASS pick, read-only pread, commit")
                activity.runOnUiThread {
                    committed = id to selection.uri
                    activity.recreate()
                }
            }
        }
        button.setOnClickListener {
            busy = true
            button.isEnabled = false
            runCheck {
                publishSample()
                activity.runOnUiThread {
                    try {
                        pick()
                    } catch (error: RuntimeException) {
                        worker.execute { fail(error) }
                    }
                }
            }
        }
        (activity.window.decorView as FrameLayout).addView(button, FrameLayout.LayoutParams(-2, -2, Gravity.CENTER))

        if (state == null) return
        val (id, uri) = committed ?: return
        committed = null
        runCheck {
            AndroidBookFiles(contentResolver, root).use { files ->
                check(id in files.keptHandles())
                try {
                    verify(files, id, uri)
                } finally {
                    files.forget(id)
                }
                check(id !in files.keptHandles() && !hasReadGrant(uri))
            }
            cleanup()
            Log.i("ChimeraSAF", "PASS recreate, reopen, forget, grant released, sample removed")
            ready("Chimera SAF PASS")
        }
    }

    private fun hasReadGrant(uri: Uri) =
        contentResolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission }

    private fun verify(files: AndroidBookFiles, id: String, uri: Uri) {
        check(hasReadGrant(uri) && !File(root, "$id.chm").exists())
        files.open(id).use {
            val fd = it.fileDescriptor
            check(it.isReadOnlyBookFd())
            check(Os.fstat(fd).st_size == sample.size.toLong())
            val bytes = ByteArray(sample.size)
            check(Os.pread(fd, bytes, 0, bytes.size, 0L) == bytes.size)
            check(bytes.contentEquals(sample))
            check(Os.pread(fd, bytes, 0, 1, 3L) == 1 && bytes[0] == sample[3])
            Log.i("ChimeraSAF", "direct=true persisted=true read-only pread bytes=${bytes.size}")
        }
    }

    private fun publishSample() {
        val uri = checkNotNull(contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI,
            ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, "Chimera-basic-utf8.chm")
                put(MediaStore.Downloads.MIME_TYPE, "application/vnd.ms-htmlhelp")
                put(MediaStore.Downloads.IS_PENDING, 1)
            }))
        published = uri
        checkNotNull(contentResolver.openOutputStream(uri)).use { it.write(sample) }
        val values = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
        check(contentResolver.update(uri, values, null, null) == 1)
    }

    private fun cleanup() {
        // 仅移除本次测试自己发布的 MediaStore 条目，绝不使用选择器返回的 URI。
        val uri = checkNotNull(published)
        published = null
        check(contentResolver.delete(uri, null, null) == 1)
    }

    override fun onActivityCreated(activity: Activity, state: Bundle?) {}
    override fun onActivityStarted(activity: Activity) {}
    override fun onActivityResumed(activity: Activity) {}
    override fun onActivityPaused(activity: Activity) {}
    override fun onActivityStopped(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
    override fun onActivityDestroyed(activity: Activity) {}
}
