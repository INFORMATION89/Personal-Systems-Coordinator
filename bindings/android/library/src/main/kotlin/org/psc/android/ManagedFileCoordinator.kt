package org.psc.android

import java.io.File
import java.io.IOException
import java.util.UUID
import uniffi.psc_ffi.FileCoordinator

/** Coordinates explicitly registered private directories in one Android process. */
class ManagedFileCoordinator(
    managedDirectories: Collection<File>,
    private val cleanup: ((File) -> Boolean)? = null,
) : FileCoordinator {
    private val managed = managedDirectories.map {
        it.canonicalFile.also { path -> require(path.isDirectory) }
    }.toSet()
    private val ownedLeases = mutableSetOf<String>()

    override fun acquire(directories: List<String>): String? = synchronized(lock) {
        val paths = try {
            directories.map { value ->
                val path = File(value)
                val canonical = path.canonicalFile
                if (path != canonical || canonical !in managed || !canonical.isDirectory) {
                    return@synchronized null
                }
                canonical
            }.toSet()
        } catch (_: IOException) {
            return@synchronized null
        } catch (_: SecurityException) {
            return@synchronized null
        }
        if (paths.isEmpty() || paths.any { requested ->
                leases.values.any { held -> held.any { overlaps(requested, it) } }
            }) return@synchronized null
        val lease = UUID.randomUUID().toString()
        leases[lease] = paths
        ownedLeases.add(lease)
        lease
    }

    override fun release(lease: String) {
        synchronized(lock) {
            if (ownedLeases.remove(lease)) leases.remove(lease)
        }
    }

    override fun removeAppFiles(lease: String, directory: String): Boolean {
        val path = File(directory)
        val held = synchronized(lock) { lease in ownedLeases && leases[lease]?.contains(path) == true }
        return held && cleanup?.invoke(path) == true
    }

    /** External app writes must participate in the same process-wide lease protocol. */
    fun <T> withAccess(directories: List<File>, action: () -> T): T {
        val lease = checkNotNull(acquire(directories.map { it.canonicalPath })) {
            "The application could not acquire a coordinated file lease."
        }
        try {
            return action()
        } finally {
            release(lease)
        }
    }

    private companion object {
        val lock = Any()
        val leases = mutableMapOf<String, Set<File>>()

        fun overlaps(a: File, b: File): Boolean =
            a.toPath().startsWith(b.toPath()) || b.toPath().startsWith(a.toPath())
    }
}
