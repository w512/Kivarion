import AppKit

/// Copies text to the pasteboard and removes only secrets it put there
/// itself. Ownership is the pasteboard's change count after our write, so a
/// copy in any other app before the timer is never touched, and the secret
/// itself is not kept here.
@MainActor
final class SecretClipboard {
    static let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
    let pasteboard: NSPasteboard
    private var owned: Int?
    private var timer: Timer?

    init(pasteboard: NSPasteboard = .general) { self.pasteboard = pasteboard }

    /// True while the pasteboard still holds a secret written here.
    var holdsSecret: Bool { owned != nil && owned == pasteboard.changeCount }

    func copy(_ text: String, secret: Bool, clearAfter seconds: Int) {
        timer?.invalidate()
        timer = nil
        pasteboard.clearContents()
        // Clipboard managers that honour the convention do not keep secrets.
        if secret { pasteboard.setData(Data(), forType: Self.concealed) }
        pasteboard.setString(text, forType: .string)
        owned = secret ? pasteboard.changeCount : nil
        guard secret, seconds > 0 else { return }
        let expected = pasteboard.changeCount
        let timer = Timer(timeInterval: TimeInterval(seconds), repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.owned == expected else { return }
                self.clear()
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    /// Removes our secret if nobody copied anything since; otherwise only
    /// forgets it.
    func clear() {
        timer?.invalidate()
        timer = nil
        if holdsSecret { pasteboard.clearContents() }
        owned = nil
    }
}
