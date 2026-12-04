import Foundation
import PSC
import XCTest

final class HostTests: XCTestCase, @unchecked Sendable {
    func testManagedCoordinatorRejectsUnregisteredDirectoriesAndReleasesItsLease() throws {
        let files = FileManager.default
        let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let managed = root.resolvingSymlinksInPath().appendingPathComponent("managed", isDirectory: true)
        let unmanaged = root.resolvingSymlinksInPath().appendingPathComponent("unmanaged", isDirectory: true)
        defer { try? files.removeItem(at: root) }
        try files.createDirectory(at: managed, withIntermediateDirectories: true)
        try files.createDirectory(at: unmanaged, withIntermediateDirectories: true)
        let coordinator = ManagedFileCoordinator(managedDirectories: [managed])
        XCTAssertNil(coordinator.acquire(directories: [unmanaged.path]))

        let lease = try XCTUnwrap(coordinator.acquire(directories: [managed.path]))
        XCTAssertNil(coordinator.acquire(directories: [managed.path]))
        coordinator.release(lease: lease)
        try coordinator.withAccess(to: [managed]) {
            try "sample".write(to: managed.appendingPathComponent("sample.md"), atomically: true, encoding: .utf8)
        }
        XCTAssertEqual(try String(contentsOf: managed.appendingPathComponent("sample.md"), encoding: .utf8), "sample")
    }
}

extension HostTests {
    func testNativeHostInitializesAndSynchronizesAFolder() async throws {
        let files = FileManager.default
        let scratch = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? files.removeItem(at: scratch) }
        func folder(_ name: String) throws -> URL {
            let path = scratch.appendingPathComponent(name, isDirectory: true)
            try files.createDirectory(at: path, withIntermediateDirectories: true)
            return path.resolvingSymlinksInPath()
        }
        let local = try folder("local")
        let state = try folder("state")
        let workspace = try folder("workspace")
        let coordinator = ManagedFileCoordinator(managedDirectories: [local, state, workspace])
        let config = Config(
            appId: "swift-test", appDisplayName: "Swift Test", appFolderName: "Sample",
            appFormat: 1, appVersion: "1", deviceLabel: "Mac Test",
            localFolder: local.path, dataDir: state.path, providerClientIds: [:], settings: nil
        )
        let psc = try Psc(config: config, platformServices: nil, fileCoordinator: coordinator)
        _ = try await psc.beginConnect(route: .folder)
        _ = try await psc.openOrCreateWorkspace(response: .initializeFolder(path: workspace.path))
        try coordinator.withAccess(to: [local]) {
            try "sample".write(to: local.appendingPathComponent("sample.md"), atomically: true, encoding: .utf8)
        }
        let report = try await psc.syncNow(budgetMs: nil, cancellation: nil)
        XCTAssertEqual(report.uploaded, 1)
        XCTAssertNil(report.error)
        XCTAssertEqual(try String(contentsOf: workspace.appendingPathComponent("Sample/sample.md"), encoding: .utf8), "sample")
    }
}
