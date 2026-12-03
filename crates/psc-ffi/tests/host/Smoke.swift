// Compiled against the generated Swift bindings in the workspace CI.
import Foundation

final class Listener: StatusListener, @unchecked Sendable {
    private let lock = NSLock()
    private var events: [StatusEvent] = []

    func statusChanged(event: StatusEvent) {
        lock.lock()
        defer { lock.unlock() }
        events.append(event)
    }

    func snapshot() -> [StatusEvent] {
        lock.lock()
        defer { lock.unlock() }
        return events
    }
}

final class OfflineServices: PlatformServices {
    func loadGithubCredential(connection: String) -> CredentialLookup {
        .unavailable
    }

    func saveGithubCredential(connection: String, credential: GitHubCredential) -> Bool {
        false
    }

    func deleteGithubCredential(connection: String) -> Bool {
        false
    }

    func isOffline() -> Bool {
        true
    }
}

final class FixtureCoordinator: FileCoordinator, @unchecked Sendable {
    private let lock = NSLock()
    private var held = false

    func acquire(directories: [String]) -> String? {
        lock.lock()
        defer { lock.unlock() }
        guard !held && !directories.isEmpty else { return nil }
        held = true
        return "swift-fixture"
    }

    func release(lease: String) {
        lock.lock()
        defer { lock.unlock() }
        precondition(held && lease == "swift-fixture")
        held = false
    }

    func removeAppFiles(lease: String, directory: String) -> Bool {
        false
    }
}

@main struct Smoke {
    static func main() async throws {
        let fs = FileManager.default
        let root = fs.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? fs.removeItem(at: root) }
        for path in ["state", "local", "workspace/PSC"] {
            try fs.createDirectory(at: root.appendingPathComponent(path), withIntermediateDirectories: true)
        }
        let config = Config(appId: "sample", appDisplayName: "Sample", appFolderName: "Sample",
                            appFormat: 1, appVersion: "1", deviceLabel: "Smoke",
                            localFolder: root.appendingPathComponent("local").path,
                            dataDir: root.appendingPathComponent("state").path,
                            providerClientIds: [:], settings: nil)
        let psc = try Psc(config: config, platformServices: nil, fileCoordinator: FixtureCoordinator())
        let listener = Listener()
        let subscription = try psc.subscribe(listener: listener)
        _ = try await psc.beginConnect(route: .folder)
        let workspace = try await psc.openOrCreateWorkspace(response: .initializeFolder(path: root.appendingPathComponent("workspace").path))
        precondition(UUID(uuidString: workspace.workspaceId) != nil)
        try "swift note".write(to: root.appendingPathComponent("local/note.md"), atomically: true, encoding: .utf8)
        let report = try await psc.syncNow(budgetMs: nil, cancellation: nil)
        precondition(report.uploaded == 1 && report.error == nil)
        let note = try String(contentsOf: root.appendingPathComponent("workspace/Sample/note.md"), encoding: .utf8)
        precondition(note == "swift note")
        let cancellation = SyncCancellation()
        cancellation.cancel()
        let cancelled = try await psc.syncNow(budgetMs: nil, cancellation: cancellation)
        guard case .Cancelled? = cancelled.error else {
            preconditionFailure("The cancelled sync returned an unexpected report")
        }
        let status = try psc.status()
        precondition(status.connected)
        try psc.disconnect(keepLocalFiles: true)
        precondition(listener.snapshot() == [.connected, .syncStarted, .syncFinished, .syncStarted, .syncFinished, .disconnected])
        withExtendedLifetime(subscription) {}
        let offline = try Psc(config: config, platformServices: OfflineServices(), fileCoordinator: nil)
        do {
            _ = try await offline.beginConnect(route: .gitHub(owner: "test-owner", repository: "sample", branch: nil))
            preconditionFailure("GitHub connect ignored the host's offline hint")
        } catch PscError.Offline {}
        print("Swift workspace initialization, sync, cancellation, and GitHub offline callback passed")
    }
}
