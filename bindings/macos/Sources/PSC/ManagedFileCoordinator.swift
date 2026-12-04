import Foundation

/// Coordinates only directories whose writers the application can account for.
/// Registering a directory is a host guarantee that all of its writers cooperate.
public final class ManagedFileCoordinator: FileCoordinator, @unchecked Sendable {
    private let managed: Set<URL>
    private let timeout: TimeInterval
    private let queue = OperationQueue()
    private let lock = NSLock()
    private var lease: Lease?

    /// The directories must exist and be controlled by the host. Arbitrary user folders
    /// or locations with uncoordinated editors are unsuitable for this coordinator.
    public init(managedDirectories: [URL], acquisitionTimeout: TimeInterval = 10) {
        managed = Set(managedDirectories.map(Self.canonical))
        timeout = acquisitionTimeout
    }

    public func acquire(directories: [String]) -> String? {
        let requested = directories.map { URL(fileURLWithPath: $0, isDirectory: true).standardizedFileURL }
        let urls = Set(requested)
        guard !urls.isEmpty, requested.allSatisfy({ Self.canonical($0).path == $0.path }),
              urls.isSubset(of: managed), timeout.isFinite, timeout > 0 else {
            return nil
        }
        let request = Lease()
        lock.lock()
        guard lease == nil else {
            lock.unlock()
            return nil
        }
        lease = request
        lock.unlock()

        let intents = urls.sorted { $0.path < $1.path }.map {
            NSFileAccessIntent.writingIntent(with: $0, options: [])
        }
        request.coordinator.coordinate(with: intents, queue: queue) { error in
            let granted = error == nil && Set(intents.map { Self.canonical($0.url) }) == urls
            request.setResult(granted)
            if granted { request.finished.wait() }
        }
        guard request.started.wait(timeout: .now() + timeout) == .success,
              request.wasGranted() else {
            release(lease: request.id)
            return nil
        }
        return request.id
    }

    public func release(lease token: String) {
        lock.lock()
        guard let current = lease, current.id == token else {
            lock.unlock()
            return
        }
        lease = nil
        lock.unlock()
        current.finished.signal()
        if !current.wasGranted() {
            current.coordinator.cancel()
        }
    }

    /// Ordinary sync is supported. App-specific file removal is left to the host.
    public func removeAppFiles(lease: String, directory: String) -> Bool { false }

    /// Use the same coordination protocol for app-owned writes.
    public func withAccess<T>(to directories: [URL], _ body: () throws -> T) throws -> T {
        guard let token = acquire(directories: directories.map { Self.canonical($0).path }) else {
            throw CoordinationError.unavailable
        }
        defer { release(lease: token) }
        return try body()
    }

    private static func canonical(_ url: URL) -> URL {
        url.standardizedFileURL.resolvingSymlinksInPath()
    }

    public enum CoordinationError: Error { case unavailable }

    private final class Lease: @unchecked Sendable {
        let id = UUID().uuidString
        let coordinator = NSFileCoordinator(filePresenter: nil)
        let started = DispatchSemaphore(value: 0)
        let finished = DispatchSemaphore(value: 0)
        private let lock = NSLock()
        private var granted = false


        func setResult(_ value: Bool) {
            lock.lock()
            granted = value
            lock.unlock()
            started.signal()
        }

        func wasGranted() -> Bool {
            lock.lock()
            defer { lock.unlock() }
            return granted
        }
    }
}
