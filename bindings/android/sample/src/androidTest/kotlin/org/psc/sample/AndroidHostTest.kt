package org.psc.sample

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkInfo
import androidx.work.WorkManager
import androidx.work.workDataOf
import java.io.File
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.psc.android.KeyStoreServices
import org.psc.android.ManagedFileCoordinator
import uniffi.psc_ffi.ConnectResponse
import uniffi.psc_ffi.CredentialLookup
import uniffi.psc_ffi.GitHubCredential
import uniffi.psc_ffi.PscException
import uniffi.psc_ffi.Route
import uniffi.psc_ffi.SyncCancellation

@RunWith(AndroidJUnit4::class)
class AndroidHostTest {
    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun keystoreRoundTripAndSelectiveDelete() {
        val namespace = "psc-keystore-test"
        val store = KeyStoreServices(context, namespace)
        val key = UUID.randomUUID().toString()
        val sibling = UUID.randomUUID().toString()
        val credential = GitHubCredential("synthetic-access", "synthetic-refresh", 4_000_000_000uL)
        try {
            assertEquals(CredentialLookup.Missing, store.loadGithubCredential(key))
            assertTrue(store.saveGithubCredential(key, credential))
            assertTrue(store.saveGithubCredential(sibling, credential))
            assertEquals(
                CredentialLookup.Available(credential),
                KeyStoreServices(context, namespace).loadGithubCredential(key),
            )
            assertTrue(store.deleteGithubCredential(key))
            assertEquals(CredentialLookup.Missing, store.loadGithubCredential(key))
            assertEquals(CredentialLookup.Available(credential), store.loadGithubCredential(sibling))
        } finally {
            store.deleteGithubCredential(key)
            store.deleteGithubCredential(sibling)
        }
    }

    @Test
    fun leasesAreSharedAcrossHostsAndRefuseAnUnmanagedDirectory() {
        val scratch = File(context.cacheDir, UUID.randomUUID().toString()).canonicalFile
        assertTrue(scratch.mkdir())
        try {
            val first = ManagedFileCoordinator(listOf(scratch))
            val second = ManagedFileCoordinator(listOf(scratch))
            assertNull(first.acquire(listOf(context.noBackupFilesDir.canonicalPath)))
            val lease = checkNotNull(first.acquire(listOf(scratch.path)))
            try {
                assertNull(second.acquire(listOf(scratch.path)))
                second.release(lease)
                assertNull(second.acquire(listOf(scratch.path)))
            } finally {
                first.release(lease)
            }
            second.withAccess(listOf(scratch)) { assertTrue(scratch.isDirectory) }
        } finally {
            scratch.delete()
        }
    }

    @Test
    fun folderSyncRunsThroughUniFfiAndWorkManager() = runBlocking {
        withTimeout(90_000) {
            val namespace = UUID.randomUUID().toString()
            SampleWorkspace(context, SampleRoute.Folder, namespace = namespace).use { folder ->
                folder.psc.beginConnect(Route.Folder)
                folder.psc.openOrCreateWorkspace(ConnectResponse.InitializeFolder(folder.workspace.path))
                folder.writeSampleNote()

                SyncCancellation().use { token ->
                    token.cancel()
                    val stopped = folder.psc.syncNow(null, token)
                    assertTrue(stopped.error is PscException.Cancelled)
                    assertFalse(File(folder.workspace, "Sample/sample.md").exists())
                }

                val job = OneTimeWorkRequestBuilder<FolderSyncWorker>()
                    .setInputData(workDataOf(FolderSyncWorker.WORKSPACE_NAMESPACE to namespace))
                    .build()
                val manager = WorkManager.getInstance(context)
                manager.enqueue(job).result.get(10, TimeUnit.SECONDS)
                try {
                    var result: WorkInfo?
                    do {
                        result = manager.getWorkInfoById(job.id).get(10, TimeUnit.SECONDS)
                        if (result?.state?.isFinished != true) kotlinx.coroutines.delay(200)
                    } while (result?.state?.isFinished != true)
                    assertEquals(WorkInfo.State.SUCCEEDED, result?.state)
                } finally {
                    manager.cancelWorkById(job.id)
                }
                assertEquals(
                    File(folder.local, "sample.md").readText(),
                    File(folder.workspace, "Sample/sample.md").readText(),
                )
                val app = folder.psc.listApps().single()
                assertEquals("psc-sample", app.appId)
                assertEquals("Sample", app.folder)
            }
        }
    }
}
