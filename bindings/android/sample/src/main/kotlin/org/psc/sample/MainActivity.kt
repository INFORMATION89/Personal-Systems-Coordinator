package org.psc.sample

import android.app.Activity
import android.os.Bundle
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.psc.android.BrowserHandoff
import uniffi.psc_ffi.ConnectResponse
import uniffi.psc_ffi.ConnectStep
import uniffi.psc_ffi.Route
import uniffi.psc_ffi.SyncCancellation

class MainActivity : Activity() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var operation: Job? = null
    private var selected: SampleWorkspace? = null
    private var syncCancellation: SyncCancellation? = null
    private lateinit var status: TextView
    private lateinit var owner: EditText
    private lateinit var repository: EditText
    private lateinit var clientId: EditText

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val spacing = (16 * resources.displayMetrics.density).toInt()
        val layout = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(spacing, spacing, spacing, spacing)
        }
        val page = ScrollView(this).apply { addView(layout) }
        page.setOnApplyWindowInsetsListener { view, insets ->
            @Suppress("DEPRECATION")
            view.setPadding(0, insets.systemWindowInsetTop, 0, insets.systemWindowInsetBottom)
            insets
        }
        setContentView(page)

        layout.addView(TextView(this).apply { text = "PSC Android Sample"; textSize = 24f })
        status = TextView(this).apply {
            text = "Connect a private sample workspace."
            setTextIsSelectable(true)
        }
        layout.addView(status)
        layout.button("Connect sample folder") { runOperation { connectFolder() } }
        layout.button("Write sample note") {
            runOperation {
                val session = active()
                withContext(Dispatchers.IO) { session.writeSampleNote() }
                status.text = "Saved the sample note."
            }
        }
        layout.button("Sync now") { runOperation { sync() } }
        layout.button("Cancel sync") { syncCancellation?.cancel() }
        layout.button("Queue folder sync") {
            runOperation {
                check(active().route == SampleRoute.Folder)
                WorkManager.getInstance(this@MainActivity).enqueueUniqueWork(
                    "psc-sample-folder-sync", ExistingWorkPolicy.KEEP,
                    OneTimeWorkRequestBuilder<FolderSyncWorker>().build(),
                )
                status.text = "Folder sync queued."
            }
        }
        owner = layout.input("GitHub owner")
        repository = layout.input("Private repository")
        clientId = layout.input("GitHub App client ID")
        layout.button("Connect GitHub") { runOperation { connectGitHub() } }
    }

    override fun onDestroy() {
        scope.cancel()
        selected?.close()
        super.onDestroy()
    }

    private suspend fun connectFolder() {
        withCandidate(SampleRoute.Folder) { session ->
            session.psc.beginConnect(Route.Folder)
            session.psc.openOrCreateWorkspace(ConnectResponse.InitializeFolder(session.workspace.path))
        }
    }

    private suspend fun connectGitHub() {
        val repoOwner = owner.text.toString().trim()
        val repoName = repository.text.toString().trim()
        val appClient = clientId.text.toString().trim()
        withCandidate(SampleRoute.GitHub, appClient) { session ->
            val step = session.psc.beginConnect(Route.GitHub(repoOwner, repoName, null))
            if (step is ConnectStep.DeviceCode) {
                status.text = "Enter this code in GitHub: ${step.userCode}"
                check(BrowserHandoff.openGitHubDeviceVerification(this, step.verificationUrl))
            }
            session.psc.completeConnect(ConnectResponse.GitHub)
        }
    }

    private suspend fun withCandidate(
        route: SampleRoute,
        client: String = "",
        connect: suspend (SampleWorkspace) -> uniffi.psc_ffi.WorkspaceInfo,
    ) {
        val candidate = withContext(Dispatchers.IO) { SampleWorkspace(this@MainActivity, route, client) }
        try {
            val workspace = connect(candidate)
            selected?.close()
            selected = candidate
            status.text = "Connected to workspace ${workspace.workspaceId}."
        } finally {
            if (selected !== candidate) candidate.close()
        }
    }

    private suspend fun sync() {
        val session = active()
        SyncCancellation().use { token ->
            syncCancellation = token
            try {
                val report = session.psc.syncNow(30_000uL, token)
                status.text = report.error?.javaClass?.simpleName
                    ?: "Uploaded ${report.uploaded}, downloaded ${report.downloaded}, preserved ${report.conflicts.size} conflicts."
            } finally {
                syncCancellation = null
            }
        }
    }

    private fun active(): SampleWorkspace = checkNotNull(selected)

    private fun runOperation(body: suspend () -> Unit) {
        if (operation?.isActive == true) return
        operation = scope.launch {
            try {
                body()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                // Display the class only so a provider value or credential cannot enter the UI.
                status.text = "Operation stopped: ${error.javaClass.simpleName}"
            }
        }
    }

    private fun LinearLayout.button(label: String, clicked: (View) -> Unit) {
        addView(Button(this@MainActivity).apply {
            text = label
            setOnClickListener(clicked)
        })
    }

    private fun LinearLayout.input(placeholder: String): EditText =
        EditText(this@MainActivity).apply {
            hint = placeholder
            setSingleLine()
            addView(this)
        }
}
