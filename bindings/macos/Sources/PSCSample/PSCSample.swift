import Foundation
import PSC
import SwiftUI

@MainActor
final class SampleModel: ObservableObject {
    @Published var owner = ""
    @Published var repository = ""
    @Published var clientID = ""
    @Published var message = "Choose the sample folder or an initialized GitHub workspace."
    @Published var busy = false
    @Published var connected = false

    private let browser = BrowserHandoff()
    private var selection: Selection?

    private struct Selection {
        let client: Psc
        let workspace: URL
        let local: URL
        let coordinator: ManagedFileCoordinator
    }
    private var cancellation: SyncCancellation?

    func connectFolder() async {
        await perform {
            let setup = try makeClient(routeName: "folder")
            _ = try await setup.client.beginConnect(route: .folder)
            let info = try await setup.client.openOrCreateWorkspace(
                response: .initializeFolder(path: setup.workspace.path)
            )
            selection = setup
            connected = true
            message = "Connected to workspace \(info.workspaceId)."
        }
    }

    func connectGitHub() async {
        await perform {
            let setup = try makeClient(routeName: "github")
            let step = try await setup.client.beginConnect(
                route: .gitHub(owner: owner, repository: repository, branch: nil)
            )
            if case let .deviceCode(verificationURL, userCode) = step {
                message = "Enter this code in GitHub: \(userCode)"
                guard let url = URL(string: verificationURL), browser.openDeviceVerification(url) else {
                    throw SampleError.browserUnavailable
                }
            }
            let info = try await setup.client.completeConnect(response: .gitHub)
            selection = setup
            connected = true
            message = "Connected to workspace \(info.workspaceId)."
        }
    }

    func sync() async {
        guard let client = selection?.client else { return }
        await perform {
            let token = SyncCancellation()
            cancellation = token
            defer { cancellation = nil }
            let report = try await client.syncNow(budgetMs: 30_000, cancellation: token)
            message = if let error = report.error {
                String(describing: error)
            } else {
                "Uploaded \(report.uploaded), downloaded \(report.downloaded), preserved \(report.conflicts.count) conflicts."
            }
        }
    }

    func writeSampleNote() async {
        await perform {
            guard let setup = selection else { return }
            try setup.coordinator.withAccess(to: [setup.local]) {
                let note = setup.local.appendingPathComponent("sample.md")
                try "# PSC sample\nEdited at \(Date().formatted())\n".write(
                    to: note, atomically: true, encoding: .utf8
                )
            }
            message = "Saved the sample note."
        }
    }

    func cancel() { cancellation?.cancel() }

    private func perform(_ action: () async throws -> Void) async {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        do {
            try await action()
        } catch {
            message = "The operation stopped. \(error)"
        }
    }

    private func makeClient(routeName: String) throws -> Selection {
        let files = FileManager.default
        let support = try files.url(
            for: .applicationSupportDirectory, in: .userDomainMask,
            appropriateFor: nil, create: true
        ).appendingPathComponent("PSC Binding Sample", isDirectory: true)
        let base = support.appendingPathComponent(routeName, isDirectory: true)
        let local = base.appendingPathComponent("Content", isDirectory: true)
        let state = base.appendingPathComponent("State", isDirectory: true)
        let workspace = base.appendingPathComponent("Workspace", isDirectory: true)
        for path in [local, state, workspace] {
            try files.createDirectory(at: path, withIntermediateDirectories: true)
        }
        let coordinator = ManagedFileCoordinator(managedDirectories: [local, state, workspace])
        let services = KeychainServices(service: "org.personal-systems-coordinator.macos-sample")
        let config = Config(
            appId: "psc-sample", appDisplayName: "PSC Sample", appFolderName: "Sample",
            appFormat: 1, appVersion: "0.1.0", deviceLabel: "macOS Sample",
            localFolder: local.path, dataDir: state.path,
            providerClientIds: clientID.isEmpty ? [:] : ["github": clientID], settings: nil
        )
        return Selection(
            client: try Psc(config: config, platformServices: services, fileCoordinator: coordinator),
            workspace: workspace, local: local, coordinator: coordinator
        )
    }

    enum SampleError: Error { case browserUnavailable }
}

@main
struct PSCSample: App {
    @StateObject private var model = SampleModel()

    var body: some Scene {
        WindowGroup("PSC macOS Sample") {
            VStack(alignment: .leading, spacing: 16) {
                Text("PSC macOS Sample").font(.title)
                HStack {
                    Button("Connect Sample Folder") { Task { await model.connectFolder() } }
                    Button("Write Sample Note") { Task { await model.writeSampleNote() } }.disabled(!model.connected)
                }
                Divider()
                TextField("GitHub owner", text: $model.owner)
                TextField("Private repository", text: $model.repository)
                TextField("GitHub App client ID", text: $model.clientID)
                Button("Connect GitHub") { Task { await model.connectGitHub() } }
                    .disabled(model.owner.isEmpty || model.repository.isEmpty)
                Divider()
                HStack {
                    Button("Sync") { Task { await model.sync() } }.disabled(!model.connected)
                    Button("Cancel Sync") { model.cancel() }.disabled(!model.busy)
                }
                Text(model.message).textSelection(.enabled)
            }
            .padding(24)
            .frame(minWidth: 460, minHeight: 355)
        }
    }
}
