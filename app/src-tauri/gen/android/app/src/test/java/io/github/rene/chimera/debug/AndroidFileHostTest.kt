package io.github.rene.chimera.debug

import android.content.Intent
import android.net.Uri
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AndroidFileHostTest {
    @get:Rule val temp = TemporaryFolder()

    @Test fun reconciliationOnlySeesCommittedIdsAndNeverDeletesTheSource() {
        val resolver = RuntimeEnvironment.getApplication().contentResolver
        val provider = Robolectric.setupContentProvider(FixtureProvider::class.java, "chimera.fixture")
        val source = File(checkNotNull(System.getProperty("chimera.fixture"))).readBytes()
        provider.book = temp.newFile("sample.chm").apply { writeBytes(source) }
        val selection = BookSelection.picked(
            Intent().setData(Uri.parse("content://chimera.fixture/book"))
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        )!!
        val root = temp.newFolder()
        val kept = AndroidBookFiles(resolver, root).use {
            val first = it.stage(selection)
            val second = it.stage(selection)
            assertTrue(it.keptHandles().isEmpty())
            it.commit(first)
            assertArrayEquals(arrayOf(first), it.keptHandles())
            it.discard(second)
            it.stage(selection)
            first
        }
        AndroidBookFiles(resolver, root).use {
            assertArrayEquals(arrayOf(kept), it.keptHandles())
            it.forget(kept)
            assertTrue(it.keptHandles().isEmpty())
        }
        assertArrayEquals(source, provider.book.readBytes())
    }
}
