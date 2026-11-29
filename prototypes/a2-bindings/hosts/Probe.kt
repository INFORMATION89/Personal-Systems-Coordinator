import kotlinx.coroutines.runBlocking
import uniffi.a2_probe.ProbeCallback
import uniffi.a2_probe.ProbeException
import uniffi.a2_probe.runProbe

private object Transform : ProbeCallback {
    override fun transform(value: Int): Int {
        check(value == 21) { "callback input differs" }
        return value * 2
    }
}

fun main() = runBlocking {
    check(runProbe(21, Transform) == 42) { "callback result differs" }

    try {
        runProbe(-1, Transform)
        error("Rust did not reject the negative input")
    } catch (error: ProbeException.Rejected) {
        check(error.message == "negative probe input")
    }
}
