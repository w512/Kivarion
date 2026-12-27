import AppKit
import KivarionNative

@main
struct KivarionApp {
    @MainActor static func main() {
        // Reports which keychain Touch ID would use; reads nothing secret.
        if CommandLine.arguments.contains("--keychain-selftest") {
            print(NativeApplication.keychainSelfTest())
            return
        }
        if CommandLine.arguments.contains("--keychain-probe") {
            print(NativeApplication.keychainStorage)
            return
        }
        if CommandLine.arguments.contains("--updater-probe") {
            print(NativeApplication.canUpdate() ? "updater: ok" : "updater: FAIL")
            return
        }
        let app = NSApplication.shared
        let delegate = NativeApplication()
        app.delegate = delegate
        app.setActivationPolicy(.regular)
        withExtendedLifetime(delegate) { app.run() }
    }
}
