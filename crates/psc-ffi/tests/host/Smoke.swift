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

@main struct Smoke {
    static func main() async throws {
        let fs = FileManager.default
        let root = fs.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? fs.removeItem(at: root) }
        for path in ["state", "local", "workspace/PSC"] {
            try fs.createDirectory(at: root.appendingPathComponent(path), withIntermediateDirectories: true)
        }
        let workspaceID = "fe87ff00-db14-4aa8-b732-7d1a930736fe"
        let metadata = """
        {"format":1,"min_reader_format":1,"workspace_id":"\(workspaceID)",
        "created_at":"2026-01-01T12:00:00Z","created_by_app":"sample"}
        """
        try metadata.write(to: root.appendingPathComponent("workspace/PSC/workspace.json"), atomically: true, encoding: .utf8)
        let config = Config(appId: "sample", appDisplayName: "Sample", appFolderName: "Sample",
                            appFormat: 1, appVersion: "1", deviceLabel: "Smoke",
                            localFolder: root.appendingPathComponent("local").path,
                            dataDir: root.appendingPathComponent("state").path,
                            providerClientIds: [:], settings: nil)
        let psc = try Psc(config: config, platformServices: nil)
        let listener = Listener()
        let subscription = try psc.subscribe(listener: listener)
        _ = try await psc.beginConnect(route: .folder)
        let workspace = try await psc.completeConnect(response: .folder(path: root.appendingPathComponent("workspace").path))
        precondition(workspace.workspaceId == workspaceID)
        let status = try psc.status()
        precondition(status.connected)
        try psc.disconnect(keepLocalFiles: true)
        precondition(listener.snapshot() == [.connected, .disconnected])
        withExtendedLifetime(subscription) {}
        let offline = try Psc(config: config, platformServices: OfflineServices())
        do {
            _ = try await offline.beginConnect(route: .gitHub(owner: "test-owner", repository: "sample", branch: nil))
            preconditionFailure("GitHub connect ignored the host's offline hint")
        } catch PscError.Offline {}
        print("Swift folder connection and GitHub offline callback passed")
    }
}
