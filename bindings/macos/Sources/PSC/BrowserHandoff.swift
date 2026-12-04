import AppKit
import AuthenticationServices

/// Presents authentication in the system browser or authentication session.
@MainActor
public final class BrowserHandoff: NSObject, ASWebAuthenticationPresentationContextProviding {
    private var session: ASWebAuthenticationSession?
    private var anchor: ASPresentationAnchor?
    private var requestID: UUID?

    /// Show the GitHub device verification page. Device flow does not return a browser callback.
    @discardableResult
    public func openDeviceVerification(_ url: URL) -> Bool {
        guard url.scheme == "https", url.host == "github.com",
              url.user == nil, url.password == nil else { return false }
        return NSWorkspace.shared.open(url)
    }

    /// Start a browser flow whose redirect is handled by the application.
    @discardableResult
    public func start(
        at url: URL,
        callbackScheme: String,
        anchor: ASPresentationAnchor,
        completion: @escaping @MainActor @Sendable (Result<URL, any Error>) -> Void
    ) -> Bool {
        guard session == nil, url.scheme == "https", url.host != nil,
              url.user == nil, url.password == nil,
              !callbackScheme.isEmpty else { return false }
        self.anchor = anchor
        let request = UUID()
        requestID = request
        let session = ASWebAuthenticationSession(url: url, callbackURLScheme: callbackScheme) { [weak self] url, error in
            Task { @MainActor in
                guard let self, self.requestID == request else { return }
                self.requestID = nil
                self.session = nil
                self.anchor = nil
                if let url, url.scheme?.caseInsensitiveCompare(callbackScheme) == .orderedSame {
                    completion(.success(url))
                } else {
                    completion(.failure(error ?? HandoffError.invalidRedirect))
                }
            }
        }
        session.presentationContextProvider = self
        self.session = session
        guard session.start() else {
            self.session = nil
            self.anchor = nil
            requestID = nil
            return false
        }
        return true
    }

    /// Cancel the active browser session.
    public func cancel() {
        session?.cancel()
    }

    public func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        anchor ?? ASPresentationAnchor()
    }

    enum HandoffError: Error { case invalidRedirect }
}
