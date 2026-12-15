package io.github.rene.chimera.debug

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Intent
import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import org.junit.Assert.*
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File
import java.io.IOException

/** 仅在本机测试中提供 A 层合成文件，不注册到产品包。 */
class FixtureProvider : ContentProvider() {
    lateinit var book: File
    var available = true
    override fun onCreate() = true
    override fun openAssetFile(uri: Uri, mode: String): AssetFileDescriptor {
        if (!available) throw SecurityException()
        check(mode == "r")
        val file = ParcelFileDescriptor.open(book, ParcelFileDescriptor.MODE_READ_ONLY)
        return AssetFileDescriptor(file, 0, AssetFileDescriptor.UNKNOWN_LENGTH)
    }
    override fun getType(uri: Uri) = "application/octet-stream"
    override fun query(uri: Uri, projection: Array<out String>?, selection: String?,
                       selectionArgs: Array<out String>?, sortOrder: String?): Cursor? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri = error("read only")
    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<out String>?): Int =
        error("read only")
    override fun delete(uri: Uri, selection: String?, args: Array<out String>?): Int = error("read only")
}

/** 模拟授权、跨进程重开与失败回滚。fd 的 pread 能力单独在 Android 上验证。 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AndroidBookFilesTest {
    @get:Rule val temp = TemporaryFolder()
    private val resolver get() = RuntimeEnvironment.getApplication().contentResolver
    private val uri = Uri.parse("content://chimera.fixture/book")
    private val grant = Intent.FLAG_GRANT_READ_URI_PERMISSION
    private val flags = grant or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
    private val picked get() = BookSelection.picked(Intent().setData(uri).addFlags(flags))!!
    private val view get() = Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, "application/vnd.ms-htmlhelp").addFlags(flags)
    private lateinit var provider: FixtureProvider
    private lateinit var root: File

    @Before fun setup() {
        root = temp.newFolder()
        provider = Robolectric.setupContentProvider(FixtureProvider::class.java, "chimera.fixture")
        provider.book = temp.newFile("basic-utf8.chm").also { file ->
            file.writeBytes(File(checkNotNull(System.getProperty("chimera.fixture"))).readBytes())
        }
    }

    private fun files(seek: Boolean = true, limit: Long = 1_000_000) =
        AndroidBookFiles(resolver, root, limit) { seek }

    private fun copies() = root.listFiles()!!.filter { it.extension in setOf("chm", "part") }
    private fun granted() = resolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission }

    @Test fun pickerRequestsLocalReadOnlyAndHandlesCancellation() {
        val intent = BookSelection.pickerIntent()
        assertEquals(Intent.ACTION_OPEN_DOCUMENT, intent.action)
        assertTrue(intent.hasCategory(Intent.CATEGORY_OPENABLE))
        assertTrue(intent.getBooleanExtra(Intent.EXTRA_LOCAL_ONLY, false))
        assertEquals(flags, intent.flags)
        assertNull(BookSelection.picked(null))
        assertNull(BookSelection.picked(Intent().setData(uri)))
        assertNull(BookSelection.picked(Intent().setData(Uri.fromFile(provider.book)).addFlags(flags)))
    }

    @Test fun viewIsExplicitReleaseOnlyAndNeverPersists() {
        assertFalse(BuildConfig.ACCEPT_VIEW)
        assertNull(BookSelection.viewed(view, false))
        assertNull(BookSelection.viewed(view.setFlags(0), true))
        assertNull(BookSelection.viewed(view.addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY), true))
        assertFalse(BookSelection.viewed(view, true)!!.persistable)
    }

    @Test fun repeatedPickSharesGrantAndDiscardDoesNotTouchKeptBook() {
        val first = files().use {
            val id = it.stage(picked)
            it.commit(id)
            val wrong = it.stage(picked)
            it.discard(wrong)
            it.discard(id)
            assertTrue(granted())
            assertTrue(copies().isEmpty())
            id
        }
        files().use {
            val second = it.stage(picked)
            it.commit(second)
            it.forget(first)
            assertTrue(granted())
            it.forget(second)
            assertFalse(granted())
            assertTrue(provider.book.isFile)
        }
    }

    @Test fun preexistingGrantIsNotOursToRelease() {
        resolver.takePersistableUriPermission(uri, grant)
        files().use { it.discard(it.stage(picked)) }
        assertTrue(granted())
    }

    @Test fun revokedGrantRequiresReselection() {
        files().use {
            val id = it.stage(picked)
            it.commit(id)
            resolver.releasePersistableUriPermission(uri, grant)
            assertThrows(IOException::class.java) { it.open(id) }
            it.forget(id)
        }
    }

    @Test fun failedReadReleasesGrant() {
        provider.available = false
        files().use { assertThrows(SecurityException::class.java) { it.stage(picked) } }
        assertFalse(granted())
        assertTrue(copies().isEmpty())
    }

    @Test fun temporaryViewSurvivesRestartAndRevocation() {
        val id = files().use {
            val id = it.stage(BookSelection.viewed(view, true)!!)
            it.commit(id)
            id
        }
        provider.available = false
        files().use {
            val bytes = ParcelFileDescriptor.AutoCloseInputStream(it.open(id)).use { input -> input.readBytes() }
            assertArrayEquals(provider.book.readBytes(), bytes)
            it.forget(id)
            it.forget(id)
            assertTrue(copies().isEmpty())
        }
    }

    @Test fun nonSeekableSourceAndInterruptedSelectionAreReclaimed() {
        val id = files(seek = false).use { it.stage(picked) }
        assertFalse(granted())
        assertArrayEquals(provider.book.readBytes(), copies().single().readBytes())
        File(root, "$id.part").writeText("partial")
        files().use {
            assertTrue(copies().isEmpty())
            assertThrows(IOException::class.java) { it.open(id) }
        }
    }

    @Test fun unknownLengthCannotExceedBudget() {
        files(seek = false, limit = provider.book.length() - 1).use {
            assertThrows(IOException::class.java) { it.stage(picked) }
            assertTrue(copies().isEmpty())
            assertFalse(granted())
        }
    }

    @Test fun interruptedDirectPickReleasesOnlyItsOwnGrantOnRestart() {
        files().use { it.stage(picked) }
        assertTrue(granted())
        files().use { assertFalse(granted()) }
        assertTrue(provider.book.isFile)
    }

    @Test fun providerSwitchToStreamingDoesNotRevokeOtherReferences() {
        val ids = files().use { books ->
            List(2) { books.stage(picked).also(books::commit) }
        }
        files(seek = false).use { books ->
            books.open(ids.first()).close()
            assertArrayEquals(provider.book.readBytes(), copies().single().readBytes())
            assertTrue(granted())
            books.forget(ids.last())
            assertFalse(granted())
        }
        provider.available = false
        files().use { books ->
            books.open(ids.first()).close()
            books.forget(ids.first())
            assertTrue(copies().isEmpty())
        }
    }

    @Test fun grantReacquiredAfterExpirySurvivesRemovalOfNewReference() {
        resolver.takePersistableUriPermission(uri, grant)
        files().use { books ->
            val old = books.stage(picked).also(books::commit)
            resolver.releasePersistableUriPermission(uri, grant)
            val fresh = books.stage(picked)
            books.discard(fresh)
            assertTrue(granted())
            books.forget(old)
            assertFalse(granted())
        }
    }
}
