package io.github.rene.chimera.debug

import android.app.AlertDialog
import android.content.DialogInterface
import android.content.Intent
import android.content.res.AssetFileDescriptor
import android.net.Uri
import android.os.Looper
import android.os.ParcelFileDescriptor
import androidx.activity.ComponentActivity
import androidx.lifecycle.ViewModelProvider
import org.junit.Assert.*
import org.junit.Test
import org.junit.Rule
import org.junit.rules.TemporaryFolder
import java.io.File
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowAlertDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29, 35])
class AndroidViewTest {
    @get:Rule val temp = TemporaryFolder()
    private val controller = Robolectric.buildActivity(ComponentActivity::class.java).create()
    private val activity get() = controller.get()
    private val inbox get() = ViewModelProvider(activity)[BookInbox::class.java]
    private val delivered = mutableListOf<BookSelection>()
    private val uri = Uri.parse("content://chimera.fixture/private")
    private val incoming get() = Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, "application/vnd.ms-htmlhelp")
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
    private val dialog get() = ShadowAlertDialog.getLatestAlertDialog()
    private fun bind() = ViewConfirmation(activity, inbox) { delivered.add(it) }
    private fun click(target: AlertDialog, button: Int = DialogInterface.BUTTON_POSITIVE) {
        target.getButton(button).performClick()
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun checkPrompt(title: String, accept: String, vararg disclosures: String) {
        inbox.receive(incoming, enabled = true, restored = false)
        bind()
        controller.start().resume()
        assertEquals(title, shadowOf(dialog).title.toString())
        assertEquals(accept, dialog.getButton(DialogInterface.BUTTON_POSITIVE).text.toString())
        val message = shadowOf(dialog).message.toString()
        for (text in disclosures) assertTrue(message, message.contains(text))
        click(dialog, DialogInterface.BUTTON_NEGATIVE)
        assertTrue(delivered.isEmpty())
    }

    @Test @Config(qualifiers = "en-rUS")
    fun englishPromptExplainsImportAndCancellation() = checkPrompt(
        "Import and open this CHM file?", "Import and open", "save a copy in the app",
        "add it to your library and open it for reading", "cancel, Chimera won’t access or import the file"
    )

    @Test @Config(qualifiers = "zh-rCN")
    fun chinesePromptExplainsImportAndCancellation() = checkPrompt(
        "导入并打开此 CHM 文件？", "导入并打开", "在应用内保存副本", "加入书库并打开阅读", "取消则不会访问或导入该文件"
    )

    @Test fun onlyExplicitDistributionViewWithTemporaryReadGrantIsEligible() {
        assertFalse(BuildConfig.ACCEPT_VIEW)
        assertNull(BookSelection.viewed(incoming, BuildConfig.ACCEPT_VIEW))
        for (intent in listOf(
            incoming.setAction(Intent.ACTION_SEND),
            incoming.setDataAndType(uri, "application/octet-stream"),
            incoming.setDataAndType(Uri.parse("file:///sample.chm"), incoming.type),
            incoming.setDataAndType(Uri.parse("content:///missing"), incoming.type),
            incoming.setFlags(Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION),
            incoming.addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        )) assertNull(BookSelection.viewed(intent, true))
        assertFalse(BookSelection.viewed(incoming, true)!!.persistable)
    }

    @Test fun coldStartWaitsForResumeAndBindingAndCannotSwapOrRepeat() {
        inbox.receive(incoming, enabled = true, restored = false)
        val prompt = bind()
        prompt.showIfReady()
        assertNull(dialog)
        controller.start().resume()
        val first = dialog
        assertTrue(first.isShowing)
        assertFalse(shadowOf(first).message.toString().contains("chimera.fixture"))
        inbox.receive(incoming.setDataAndType(Uri.parse("content://other/book"), incoming.type), true, false)
        prompt.showIfReady()
        assertSame(first, dialog)
        assertTrue(delivered.isEmpty())
        click(first)
        click(first)
        assertEquals(uri, delivered.single().uri)
        assertFalse(delivered.single().persistable)
        assertNull(inbox.view)
    }

    @Test fun hotStartCancelBackAndRetryDoNotReopen() {
        controller.start().resume()
        val prompt = bind()
        fun send() {
            inbox.receive(incoming, true, false)
            prompt.showIfReady()
        }
        send()
        click(dialog, DialogInterface.BUTTON_NEGATIVE)
        assertNull(inbox.view)
        send()
        dialog.cancel()
        shadowOf(Looper.getMainLooper()).idle()
        assertNull(inbox.view)
        assertTrue(delivered.isEmpty())
        send()
        click(dialog)
        assertEquals(1, delivered.size)
    }

    @Test fun cancellationImmediatelyBeforePauseDoesNotResurface() {
        controller.start().resume()
        inbox.receive(incoming, true, false)
        bind()
        dialog.cancel()
        controller.pause().resume()
        shadowOf(Looper.getMainLooper()).idle()
        assertNull(inbox.view)
        assertFalse(dialog.isShowing)
        assertTrue(delivered.isEmpty())
    }

    @Test fun onlyConfirmationCanStageAndTheCopyNeedsNoPersistentGrant() {
        val provider = Robolectric.setupContentProvider(FixtureProvider::class.java, "chimera.fixture")
        val sample = File(checkNotNull(System.getProperty("chimera.fixture"))).readBytes()
        provider.book = temp.newFile("sample.chm").apply { writeBytes(sample) }
        var accesses = 0
        provider.asset = {
            accesses++
            AssetFileDescriptor(ParcelFileDescriptor.open(provider.book, ParcelFileDescriptor.MODE_READ_ONLY),
                0, sample.size.toLong())
        }
        val resolver = activity.contentResolver
        val root = temp.newFolder()
        controller.start().resume()
        AndroidBookFiles(resolver, root).use { books ->
            var handle: String? = null
            val prompt = ViewConfirmation(activity, inbox) { handle = books.stage(it) }
            inbox.receive(incoming, true, false)
            prompt.showIfReady()
            assertNull(handle)
            assertEquals(0, accesses)
            click(dialog, DialogInterface.BUTTON_NEGATIVE)
            assertNull(handle)
            assertEquals(0, accesses)
            inbox.receive(incoming, true, false)
            prompt.showIfReady()
            click(dialog)
            val id = checkNotNull(handle)
            assertEquals(1, accesses)
            provider.available = false
            ParcelFileDescriptor.AutoCloseInputStream(books.open(id)).use {
                assertArrayEquals(sample, it.readBytes())
            }
            assertTrue(resolver.persistedUriPermissions.isEmpty())
            assertTrue(books.keptHandles().isEmpty())
            books.discard(id)
            assertFalse(root.listFiles()!!.any { it.extension in setOf("chm", "part") })
        }
    }

    @Test fun confirmedCopiesSurviveRegistrationAndOnlyFailedRegistrationIsRolledBack() {
        val provider = Robolectric.setupContentProvider(FixtureProvider::class.java, "chimera.fixture")
        val sample = File(checkNotNull(System.getProperty("chimera.fixture"))).readBytes()
        provider.book = temp.newFile("book.chm").apply { writeBytes(sample) }
        val root = temp.newFolder()
        controller.start().resume()
        val handles = mutableListOf<String>()
        AndroidBookFiles(activity.contentResolver, root).use { books ->
            val prompt = ViewConfirmation(activity, inbox) { handles.add(books.stage(it)) }
            repeat(2) {
                inbox.receive(incoming, true, false)
                prompt.showIfReady()
                click(dialog)
                books.commit(handles.last())
            }
            assertEquals(2, books.keptHandles().size)
            // 模拟 Rust 书库事务拒绝第二次登记时对已提交副本的补偿。
            books.forget(handles.last())
            assertFalse(File(root, "${handles.last()}.chm").exists())
        }
        provider.available = false
        AndroidBookFiles(activity.contentResolver, root).use { books ->
            assertEquals(handles.first(), books.keptHandles().single())
            ParcelFileDescriptor.AutoCloseInputStream(books.open(handles.first())).use {
                assertArrayEquals(sample, it.readBytes())
            }
        }
    }

    @Test fun recreationKeepsOnlyUnconfirmedSelectionAndRejectsStaleClicks() {
        controller.start().resume()
        inbox.receive(incoming, true, false)
        bind()
        val old = dialog
        controller.recreate()
        assertFalse(old.isShowing)
        bind()
        assertNotSame(old, dialog)
        click(old)
        assertTrue(delivered.isEmpty())
        click(dialog)
        controller.recreate()
        bind()
        assertNull(inbox.view)
        assertFalse(dialog.isShowing)
        assertEquals(1, delivered.size)
    }

    @Test fun finishingAndProcessRestoreCannotReplayTheLaunchIntent() {
        controller.start().resume()
        inbox.receive(incoming, true, false)
        bind()
        val old = dialog
        activity.finish()
        controller.pause().stop().destroy()
        click(old)
        assertTrue(delivered.isEmpty())
        val fresh = BookInbox()
        fresh.receive(incoming, enabled = true, restored = true)
        assertNull(fresh.view)
    }
}
