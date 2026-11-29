// UniFFI's generated callback protocol requires a reference type.
private final class Transform: ProbeCallback {
    func transform(value: Int32) -> Int32 {
        precondition(value == 21, "callback input differs")
        return value * 2
    }
}

@main
struct BindingProbe {
    static func main() async throws {
        let value = try await runProbe(value: 21, callback: Transform())
        precondition(value == 42, "callback result differs")

        do {
            _ = try await runProbe(value: -1, callback: Transform())
            preconditionFailure("Rust did not reject the negative input")
        } catch let error as ProbeException {
            precondition(error == .Rejected(message: "negative probe input"))
        }
    }
}
