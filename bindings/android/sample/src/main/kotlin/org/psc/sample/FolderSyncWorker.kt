package org.psc.sample

import android.content.Context
import androidx.work.CoroutineWorker
import androidx.work.WorkerParameters
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.psc_ffi.ConnectResponse
import uniffi.psc_ffi.PscException
import uniffi.psc_ffi.Route
import uniffi.psc_ffi.SyncCancellation

/** Reopens an already initialized, private folder workspace in the app's process. */
class FolderSyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        try {
            val namespace = inputData.getString(WORKSPACE_NAMESPACE) ?: SampleWorkspace.DEFAULT_NAMESPACE
            SampleWorkspace(applicationContext, SampleRoute.Folder, namespace = namespace).use { session ->
                session.psc.beginConnect(Route.Folder)
                session.psc.completeConnect(ConnectResponse.Folder(session.workspace.path))
                SyncCancellation().use { cancellation ->
                    try {
                        val report = session.psc.syncNow(20_000uL, cancellation)
                        when (report.error) {
                            null -> Result.success()
                            is PscException.GuardUnavailable,
                            is PscException.SyncInProgress,
                            is PscException.Cancelled -> Result.retry()
                            else -> Result.failure()
                        }
                    } catch (stopped: CancellationException) {
                        cancellation.cancel()
                        throw stopped
                    }
                }
            }
        } catch (_: PscException.SyncInProgress) {
            Result.retry()
        } catch (_: PscException) {
            Result.failure()
        } catch (_: IOException) {
            Result.retry()
        } catch (_: IllegalArgumentException) {
            Result.failure()
        }
    }

    companion object {
        const val WORKSPACE_NAMESPACE = "pscWorkspaceNamespace"
    }
}
