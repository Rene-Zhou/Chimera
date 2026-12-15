package io.github.rene.chimera.debug

import android.app.Activity
import android.app.Application
import android.content.ContentValues
import android.net.Uri
import android.os.Bundle
import android.provider.MediaStore
import android.system.Os
import android.system.OsConstants
import android.util.Log
import android.view.Gravity
import android.widget.Button
import android.widget.FrameLayout
import java.io.File
import java.util.concurrent.Executors

/** 仅显式启用的调试验收包使用，设备须为独占的空白测试模拟器。 */
class BookSmoke : Application(), Application.ActivityLifecycleCallbacks {
    private val worker = Executors.newSingleThreadExecutor()
    private val sample by lazy { assets.open("basic-utf8.chm").use { it.readBytes() } }
    private val root by lazy { File(noBackupFilesDir, "smoke") }
    private var published: Uri? = null
    private var selected: String? = null
    private var started = false
    private var restored = false

    override fun onCreate() {
        super.onCreate()
        registerActivityLifecycleCallbacks(this)
    }

    override fun onActivityPostResumed(activity: Activity) {
        if (activity !is MainActivity) return
        if (!started) {
            started = true
            val button = Button(activity).apply {
                text = "Chimera SAF"
                setOnClickListener {
                    isEnabled = false
                    worker.execute {
                        publishSample()
                        activity.runOnUiThread { activity.pick() }
                    }
                }
            }
            (activity.window.decorView as FrameLayout).addView(button, FrameLayout.LayoutParams(-2, -2, Gravity.CENTER))
            activity.bindHost(picked = {
                val selection = activity.consumePicked()
                worker.execute {
                    if (selection != null) {
                        AndroidBookFiles(contentResolver, root).use { files ->
                            val id = files.stage(selection)
                            try {
                                verify(files, id)
                                files.commit(id)
                            } finally {
                                files.discard(id)
                            }
                            activity.runOnUiThread {
                                selected = id
                                activity.recreate()
                            }
                        }
                        Log.i("ChimeraSAF", "PASS pick, read-only pread, commit")
                    } else {
                        cleanup()
                        activity.runOnUiThread { button.isEnabled = true }
                    }
                }
            }, view = {}, save = {})
        } else if (restored) {
            val id = selected ?: return
            selected = null
            worker.execute {
                AndroidBookFiles(contentResolver, root).use { files ->
                    verify(files, id)
                    files.forget(id)
                }
                cleanup()
                Log.i("ChimeraSAF", "PASS recreate, reopen, forget")
            }
        }
    }

    private fun verify(files: AndroidBookFiles, id: String) {
        files.open(id).use {
            val fd = it.fileDescriptor
            check(Os.fcntlInt(fd, OsConstants.F_GETFL, 0) and OsConstants.O_ACCMODE == OsConstants.O_RDONLY)
            check(Os.fstat(fd).st_size == sample.size.toLong())
            val bytes = ByteArray(sample.size)
            check(Os.pread(fd, bytes, 0, bytes.size, 0L) == bytes.size)
            check(bytes.contentEquals(sample))
            check(Os.pread(fd, bytes, 0, 1, 3L) == 1 && bytes[0] == sample[3])
            Log.i("ChimeraSAF", "direct=" + !File(root, "$id.chm").exists())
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
        contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
    }

    private fun cleanup() {
        // 仅移除本次测试自己发布的 MediaStore 条目，绝不使用选择器返回的 URI。
        published?.let { contentResolver.delete(it, null, null) }
        published = null
    }

    override fun onActivityCreated(activity: Activity, state: Bundle?) {
        if (activity is MainActivity) restored = state != null && selected != null
    }
    override fun onActivityStarted(activity: Activity) {}
    override fun onActivityResumed(activity: Activity) {}
    override fun onActivityPaused(activity: Activity) {}
    override fun onActivityStopped(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
    override fun onActivityDestroyed(activity: Activity) {}
}
