package io.github.rene.chimera.debug

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Intent
import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.system.ErrnoException
import android.system.OsConstants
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
import org.robolectric.shadows.ShadowSystemClock
import java.io.File
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.CyclicBarrier
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** 仅在本机测试中提供 A 层合成文件，不注册到产品包。 */
class FixtureProvider : ContentProvider() {
    lateinit var book: File
    var available = true
    var declaredLength = AssetFileDescriptor.UNKNOWN_LENGTH
    var asset: (() -> AssetFileDescriptor)? = null
    override fun onCreate() = true
    override fun openAssetFile(uri: Uri, mode: String): AssetFileDescriptor {
        if (!available) throw SecurityException()
        check(mode == "r")
        asset?.let { return it() }
        val file = ParcelFileDescriptor.open(book, ParcelFileDescriptor.MODE_READ_ONLY)
        return AssetFileDescriptor(file, 0, declaredLength)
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

    private fun keptSource() = files().use { books -> books.stage(picked).also(books::commit) }

    private fun ParcelFileDescriptor.bytes() =
        ParcelFileDescriptor.AutoCloseInputStream(this).use { it.readBytes() }

    private fun copies() = root.listFiles()!!.filter { it.extension in setOf("chm", "part") }
    private fun granted() = resolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission }

    private fun pipe(offset: Long = 0, length: Long = AssetFileDescriptor.UNKNOWN_LENGTH) {
        PipeOs.flags = 0
        PipeOs.mode = OsConstants.S_IFIFO
        PipeOs.fileSize = 0L
        PipeOs.probes = 0
        PipeOs.onPoll = { 0 }
        PipeOs.onRead = { _, _ -> error("unexpected read") }
        provider.asset = {
            val source = ParcelFileDescriptor.open(provider.book, ParcelFileDescriptor.MODE_READ_ONLY)
            PipeOs.pipe = source.fileDescriptor
            AssetFileDescriptor(source, offset, length)
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun directAccessChecksReadOnlyAndProbesLastByteOnEachOpen() {
        pipe()
        PipeOs.mode = OsConstants.S_IFREG
        PipeOs.fileSize = provider.book.length()
        AndroidBookFiles(resolver, root).use { books ->
            val id = books.stage(picked).also(books::commit)
            assertTrue(granted())
            assertTrue(copies().isEmpty())
            books.open(id).close()
            assertEquals(2, PipeOs.probes)
            PipeOs.flags = OsConstants.O_RDWR
            val copy = books.stage(picked)
            assertEquals(2, PipeOs.probes)
            assertArrayEquals(provider.book.readBytes(), books.open(copy).bytes())
            assertTrue(granted())
            books.discard(copy)
            books.forget(id)
        }
    }

    @Config(sdk = [29], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun missingNativeRegistrationAndFlagErrorsCanBeRetried() {
        pipe()
        AndroidBookFiles(resolver, root).use { books ->
            fun reject(message: String) {
                val error = assertThrows(IOException::class.java) { books.stage(picked) }
                assertEquals(message, error.message)
                assertFalse(PipeOs.pipe.valid())
                assertFalse(granted())
                assertTrue(copies().isEmpty())
            }
            try {
                LegacyFdShadow.missing = true
                reject("Book descriptor adapter unavailable")
                LegacyFdShadow.missing = false
                LegacyFdShadow.refuseRegistration = true
                reject("Cannot register book descriptor adapter")
                LegacyFdShadow.refuseRegistration = false
                LegacyFdShadow.failOperation = 1
                reject("Cannot access book descriptor flags")
                LegacyFdShadow.failOperation = 2
                reject("Cannot access book descriptor flags")
                pipe()
                PipeOs.mode = OsConstants.S_IFREG
                PipeOs.fileSize = provider.book.length()
                LegacyFdShadow.failOperation = 0
                reject("Cannot access book descriptor flags")
            } finally {
                LegacyFdShadow.missing = false
                LegacyFdShadow.refuseRegistration = false
                LegacyFdShadow.failOperation = null
            }
            val id = books.stage(picked)
            assertEquals(1, PipeOs.probes)
            books.discard(id)
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun restoringBlockingModePreservesOtherChanges() {
        pipe()
        PipeOs.onPoll = {
            assertTrue(PipeOs.flags and OsConstants.O_NONBLOCK != 0)
            PipeOs.flags = PipeOs.flags or OsConstants.O_APPEND
            0
        }
        AndroidBookFiles(resolver, root).use { books ->
            assertThrows(IOException::class.java) { books.stage(picked) }
            assertEquals(OsConstants.O_APPEND, PipeOs.flags)
        }
    }

    @Config(sdk = [29, 35])
    @Test fun regularSliceKeepsAndroidOffsetAndLength() {
        provider.asset = {
            val source = ParcelFileDescriptor.open(provider.book, ParcelFileDescriptor.MODE_READ_ONLY)
            AssetFileDescriptor(source, 7, 3)
        }
        files(seek = false, limit = 3).use { books ->
            val id = books.stage(picked)
            assertArrayEquals(provider.book.readBytes().copyOfRange(7, 10), books.open(id).bytes())
            books.discard(id)
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun silentPicksRollBackOnlyTheirOwnGrantsAndCloseEveryReader() {
        pipe()
        files(seek = false).use { books ->
            repeat(10) {
                val error = assertThrows(IOException::class.java) { books.stage(picked) }
                assertEquals("Book stream timed out", error.message)
                assertFalse(PipeOs.pipe.valid())
                assertEquals(0, PipeOs.flags)
                assertFalse(granted())
                assertTrue(copies().isEmpty())
            }
            resolver.takePersistableUriPermission(uri, grant)
            assertThrows(IOException::class.java) { books.stage(picked) }
            assertTrue(granted())
            resolver.releasePersistableUriPermission(uri, grant)
        }
        provider.asset = null
        val kept = keptSource()
        pipe()
        files(seek = false).use { books ->
            assertThrows(IOException::class.java) { books.stage(picked) }
            assertTrue(granted())
            assertArrayEquals(arrayOf(kept), books.keptHandles())
            books.forget(kept)
            assertFalse(granted())
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun reliableEofChecksProviderErrorBeforePublishing() {
        pipe()
        var checked = false
        provider.asset = {
            val source = ParcelFileDescriptor.open(provider.book, ParcelFileDescriptor.MODE_READ_ONLY)
            PipeOs.pipe = source.fileDescriptor
            val reliable = object : ParcelFileDescriptor(source) {
                override fun canDetectErrors() = true
                override fun checkError() {
                    checked = true
                    throw IOException("synthetic provider error")
                }
            }
            AssetFileDescriptor(reliable, 0, AssetFileDescriptor.UNKNOWN_LENGTH)
        }
        var sent = false
        PipeOs.onPoll = { OsConstants.POLLHUP }
        PipeOs.onRead = { _, _ ->
            if (sent) 0 else {
                sent = true
                1
            }
        }
        AndroidBookFiles(resolver, root).use { books ->
            val error = assertThrows(IOException::class.java) { books.stage(picked) }
            assertEquals("synthetic provider error", error.message)
            assertTrue(checked)
            assertFalse(PipeOs.pipe.valid())
            assertTrue(copies().isEmpty())
            assertFalse(granted())
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun slowUnknownStreamResetsOnlyOnProgressAndDrainsHangup() {
        pipe()
        val input = byteArrayOf(1, 2, 3)
        var index = 0
        PipeOs.flags = OsConstants.O_NONBLOCK
        PipeOs.onPoll = { wait ->
            assertEquals(30_000, wait)
            ShadowSystemClock.advanceBy(20, TimeUnit.SECONDS)
            if (index >= 2) OsConstants.POLLHUP else OsConstants.POLLIN
        }
        PipeOs.onRead = { bytes, _ ->
            if (index == input.size) 0 else {
                bytes[0] = input[index++]
                1
            }
        }
        files(seek = false, limit = 3).use { books ->
            val id = books.stage(picked)
            assertArrayEquals(input, books.open(id).bytes())
            assertFalse(granted())
            assertEquals(OsConstants.O_NONBLOCK, PipeOs.flags)
            books.discard(id)
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun retriesWithoutBytesDoNotExtendDeadline() {
        pipe()
        PipeOs.mode = OsConstants.S_IFSOCK
        val waits = mutableListOf<Int>()
        PipeOs.onPoll = { wait ->
            waits.add(wait)
            check(waits.size <= 3)
            ShadowSystemClock.advanceBy(10, TimeUnit.SECONDS)
            if (waits.size == 1) throw ErrnoException("poll", OsConstants.EINTR)
            OsConstants.POLLIN
        }
        PipeOs.onRead = { _, _ -> throw ErrnoException("read", OsConstants.EAGAIN) }
        files(seek = false).use { books ->
            val error = assertThrows(IOException::class.java) { books.stage(picked) }
            assertEquals("Book stream timed out", error.message)
            assertEquals(listOf(30_000, 20_000, 10_000), waits)
            assertFalse(PipeOs.pipe.valid())
            assertTrue(copies().isEmpty())
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun pipeCopiesOnlyDeclaredSliceWithoutWaitingForEof() {
        pipe(offset = 2, length = 3)
        val input = byteArrayOf(0, 0, 1, 2, 3, 0)
        var index = 0
        PipeOs.onPoll = { OsConstants.POLLIN }
        PipeOs.onRead = { bytes, length ->
            check(index < 5)
            val count = minOf(2, length)
            input.copyInto(bytes, 0, index, index + count)
            index += count
            count
        }
        files(seek = false, limit = 3).use { books ->
            val id = books.stage(picked)
            assertArrayEquals(byteArrayOf(1, 2, 3), books.open(id).bytes())
            assertEquals(5, index)
            books.discard(id)
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun invalidStreamsNeverPublishPartialCopies() {
        files(seek = false, limit = 3).use { books ->
            fun reject() {
                assertThrows(IOException::class.java) { books.stage(picked) }
                assertFalse(PipeOs.pipe.valid())
                assertTrue(copies().isEmpty())
                assertFalse(granted())
            }
            pipe()
            PipeOs.onPoll = { OsConstants.POLLIN }
            PipeOs.onRead = { _, _ -> 4 }
            reject()
            pipe(length = 3)
            PipeOs.onPoll = { OsConstants.POLLHUP }
            PipeOs.onRead = { _, _ -> 0 }
            reject()
            pipe(offset = 1, length = 2)
            reject()
            pipe()
            PipeOs.onPoll = { OsConstants.POLLERR }
            reject()
        }
    }

    @Config(sdk = [29, 35], shadows = [PipeOs::class, LegacyFdShadow::class])
    @Test fun stalledReopenDoesNotBlockUnrelatedBook() {
        val id = keptSource()
        val other = files().use { books ->
            books.stage(BookSelection.viewed(view, true)!!).also(books::commit)
        }
        val stalled = CountDownLatch(1)
        val release = CountDownLatch(1)
        pipe()
        var sent = false
        PipeOs.onPoll = { wait ->
            assertEquals(30_000, wait)
            if (!sent) OsConstants.POLLIN else {
                stalled.countDown()
                check(release.await(5, TimeUnit.SECONDS))
                0
            }
        }
        PipeOs.onRead = { bytes, _ ->
            sent = true
            provider.book.readBytes().copyInto(bytes, endIndex = 7)
            7
        }
        files(seek = false).use { books ->
            val worker = Executors.newSingleThreadExecutor()
            try {
                val first = worker.submit { books.open(id).close() }
                assertTrue(stalled.await(5, TimeUnit.SECONDS))
                val next = worker.submit<ByteArray> { books.open(other).bytes() }
                assertFalse(next.isDone)
                assertEquals(7L, File(root, "$id.part").length())
                release.countDown()
                val error = assertThrows(ExecutionException::class.java) { first.get(2, TimeUnit.SECONDS) }
                assertTrue(error.cause is IOException)
                assertEquals("Book stream timed out", error.cause?.message)
                assertArrayEquals(provider.book.readBytes(), next.get(2, TimeUnit.SECONDS))
                assertFalse(PipeOs.pipe.valid())
                assertTrue(granted())
                assertFalse(File(root, "$id.part").exists())
                provider.asset = null
                assertArrayEquals(provider.book.readBytes(), books.open(id).bytes())
            } finally {
                release.countDown()
                worker.shutdown()
                assertTrue(worker.awaitTermination(5, TimeUnit.SECONDS))
            }
        }
    }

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

    @Test fun discardRetriesFailedRemovalButLeavesKeptCopiesAlone() {
        files(seek = false).use { books ->
            val id = books.stage(picked)
            val copy = File(root, "$id.chm")
            val blocker = File(root, "$id.part/child")
            check(blocker.parentFile!!.mkdir())
            blocker.writeText("busy")
            assertThrows(IOException::class.java) { books.discard(id) }
            assertTrue(copy.isFile)
            assertThrows(IOException::class.java) { books.open(id) }
            check(blocker.delete())
            books.discard(id)
            assertFalse(copy.exists())
            assertFalse(blocker.parentFile!!.exists())
            books.discard(id)

            val kept = books.stage(picked)
            books.commit(kept)
            books.discard(kept)
            assertTrue(File(root, "$kept.chm").isFile)
            assertTrue(kept in books.keptHandles())
            books.forget(kept)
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
        val first = keptSource()
        val second = keptSource()
        files(seek = false).use { books ->
            assertArrayEquals(provider.book.readBytes(), books.open(first).bytes())
            books.forget(second)
            assertTrue(granted())
            assertTrue(copies().isEmpty())
            books.forget(first)
            assertFalse(granted())
        }
    }

    @Test fun wrongBookDoesNotReplaceRegisteredSource() {
        val id = keptSource()
        val original = provider.book.readBytes()
        val wrong = original.clone().apply { this[lastIndex] = (last() + 1).toByte() }
        provider.book.writeBytes(wrong)
        files(seek = false).use { books ->
            assertArrayEquals(wrong, books.open(id).bytes())
            // 模拟宿主在读取后拒绝内容哈希不匹配的文件。
            books.discard(id)
        }
        provider.book.writeBytes(original)
        files(seek = false).use { books ->
            assertArrayEquals(original, books.open(id).bytes())
            assertTrue(granted())
            assertTrue(copies().isEmpty())
        }
    }

    @Test fun truncatedUnknownStreamCanBeRetriedWhenProviderRecovers() {
        val id = keptSource()
        val original = provider.book.readBytes()
        provider.book.writeBytes(original.copyOf(7))
        files(seek = false).use { books ->
            assertEquals(7, books.open(id).bytes().size)
            provider.book.writeBytes(original)
            assertArrayEquals(original, books.open(id).bytes())
            assertTrue(granted())
        }
    }

    @Test fun declaredShortAndOversizedStreamsLeaveSourceRetryable() {
        val id = keptSource()
        provider.declaredLength = provider.book.length() + 1
        files(seek = false).use { books -> assertThrows(IOException::class.java) { books.open(id) } }
        provider.declaredLength = AssetFileDescriptor.UNKNOWN_LENGTH
        files(seek = false, limit = 4).use { books ->
            assertThrows(IOException::class.java) { books.open(id) }
        }
        assertTrue(granted())
        assertTrue(copies().isEmpty())
        files(seek = false).use { assertArrayEquals(provider.book.readBytes(), it.open(id).bytes()) }
    }

    @Test fun interruptedReopenCleansPartialWithoutLosingGrantOrPrivateBook() {
        val id = keptSource()
        val local = files().use { books ->
            books.stage(BookSelection.viewed(view, true)!!).also(books::commit)
        }
        File(root, "$id.part").writeText("partial")
        files(seek = false).use { books ->
            assertEquals(listOf(File(root, "$local.chm")), copies())
            assertArrayEquals(provider.book.readBytes(), books.open(local).bytes())
            assertArrayEquals(provider.book.readBytes(), books.open(id).bytes())
            assertTrue(granted())
            assertEquals(listOf(File(root, "$local.chm")), copies())
        }
    }

    @Test fun overlappingReadersGetIndependentSnapshotsWithoutNamedFiles() {
        val id = keptSource()
        val original = provider.book.readBytes()
        val other = original.copyOf(9)
        files(seek = false).use { books ->
            books.open(id).use { first ->
                provider.book.writeBytes(other)
                books.open(id).use { second ->
                    assertArrayEquals(other, second.bytes())
                    assertTrue(copies().isEmpty())
                }
                assertArrayEquals(original, first.bytes())
            }
            assertTrue(granted())
        }
    }

    @Test fun concurrentReopensKeepIndependentReadPositions() {
        val id = keptSource()
        val expected = provider.book.readBytes()
        val readers = Executors.newFixedThreadPool(3)
        val ready = CyclicBarrier(3)
        files(seek = false).use { books ->
            try {
                val results = List(3) {
                    readers.submit<ByteArray> {
                        books.open(id).use { reader ->
                            // 等另外两个线程也拿到描述符，之后各自从起点读取。
                            ready.await(10, TimeUnit.SECONDS)
                            reader.bytes()
                        }
                    }
                }
                results.forEach { assertArrayEquals(expected, it.get(15, TimeUnit.SECONDS)) }
                assertTrue(copies().isEmpty())
                assertTrue(granted())
            } finally {
                readers.shutdownNow()
            }
        }
    }

    @Test fun resumedSeekableProviderIsUsedAndRevocationIsRespected() {
        val id = keptSource()
        files(seek = false).use { it.open(id).close() }
        provider.available = false
        files().use { books ->
            assertThrows(SecurityException::class.java) { books.open(id) }
            provider.available = true
            assertArrayEquals(provider.book.readBytes(), books.open(id).bytes())
            resolver.releasePersistableUriPermission(uri, grant)
            assertThrows(IOException::class.java) { books.open(id) }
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
