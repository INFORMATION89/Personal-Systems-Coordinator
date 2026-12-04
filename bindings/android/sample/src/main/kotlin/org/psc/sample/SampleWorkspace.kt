package org.psc.sample

import android.content.Context
import java.io.File
import org.psc.android.KeyStoreServices
import org.psc.android.ManagedFileCoordinator
import uniffi.psc_ffi.Config
import uniffi.psc_ffi.Psc

internal enum class SampleRoute(val id: String) { Folder("folder"), GitHub("github") }

internal class SampleWorkspace(
    context: Context,
    val route: SampleRoute,
    clientId: String = "",
    namespace: String = DEFAULT_NAMESPACE,
) : AutoCloseable {
    private val root = File(context.noBackupFilesDir, "psc-sample/${validated(namespace)}/${route.id}")
    val local = directory("content")
    val workspace = directory("workspace")
    private val state = directory("state")
    private val coordinator = ManagedFileCoordinator(listOf(local, state, workspace))
    val psc = Psc(
        config = Config(
            // Match the macOS sample so both can join the same GitHub workspace.
            appId = "psc-sample", appDisplayName = "PSC Sample",
            appFolderName = "Sample", appFormat = 1u, appVersion = "0.1.0",
            deviceLabel = android.os.Build.MODEL.ifBlank { "Android" },
            localFolder = local.path, dataDir = state.path,
            providerClientIds = if (clientId.isBlank()) emptyMap() else mapOf("github" to clientId),
            settings = null,
        ),
        platformServices = KeyStoreServices(context, "psc-android-sample"),
        fileCoordinator = coordinator,
    )

    fun writeSampleNote() {
        coordinator.withAccess(listOf(local)) {
            File(local, "sample.md").writeText("# PSC sample\nEdited from Android.\n")
        }
    }

    override fun close() { psc.close() }

    companion object {
        const val DEFAULT_NAMESPACE = "default"

        private fun validated(namespace: String): String {
            require(namespace.matches(Regex("[a-z0-9-]{1,64}")))
            return namespace
        }
    }

    private fun directory(name: String): File = File(root, name).canonicalFile.also {
        check(it.isDirectory || it.mkdirs() || it.isDirectory)
    }
}
