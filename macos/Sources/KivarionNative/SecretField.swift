import AppKit
import SwiftUI

/// A password being typed, with a button that shows it as text. The model
/// keeps what is shown, so leaving the app, minimising the window or locking
/// hides every field at once. Fields with one `id` are shown together.
struct SecretField: View {
    @ObservedObject var model: VaultModel
    let id: String
    let title: String
    @Binding var text: String
    /// The placeholder, if it differs from the title.
    var prompt: String?
    /// A confirmation follows the button of the field above it.
    var button = true
    var autofocus = false
    var submit: () -> Void = {}
    @FocusState private var focused: Bool

    private var placeholder: Text? { prompt.map { Text($0) } }
    private var shown: Bool { model.shownSecrets.contains(id) }

    var body: some View {
        HStack(spacing: 6) {
            Group {
                if shown {
                    TextField(title, text: $text, prompt: placeholder).autocorrectionDisabled()
                } else {
                    SecureField(title, text: $text, prompt: placeholder)
                }
            }
            .focused($focused).onSubmit(submit)
            .onChange(of: shown) { _ in if focused { returnFocus() } }
            if button {
                Button {
                    model.toggleSecret(id)
                } label: {
                    Image(systemName: shown ? "eye.slash" : "eye").frame(width: 22, height: 22)
                }.buttonStyle(.borderless)
                    .accessibilityLabel(shown ? "Hide \(title)" : "Show \(title)")
                    .help(shown ? "Hide" : "Show")
            } else {
                Color.clear.frame(width: 22, height: 22)
            }
        }
        .onAppear { if autofocus { focused = true } }
        .onDisappear { model.hideSecrets([id]) }
    }

    /// The other kind of field took the place of the focused one. AppKit
    /// selects all text on focus, and the next key would replace it.
    private func returnFocus() {
        DispatchQueue.main.async {
            focused = true
            DispatchQueue.main.async {
                // Not only the key window: the field also changes when the app
                // loses the focus.
                for window in NSApp.windows {
                    guard let editor = window.firstResponder as? NSTextView, editor.isFieldEditor
                    else { continue }
                    editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
                }
            }
        }
    }
}

extension VaultModel {
    func toggleSecret(_ id: String) {
        if shownSecrets.contains(id) { hideSecrets([id]) } else if !opening { shownSecrets.insert(id) }
    }

    func hideSecrets(_ ids: Set<String>? = nil) {
        let hiding = ids.map(shownSecrets.intersection) ?? shownSecrets
        guard !hiding.isEmpty else { return }
        shownSecrets.subtract(hiding)
        // Unlike a secure field, a plain one leaves the typed text in undo.
        for window in NSApp?.windows ?? [] { window.undoManager?.removeAllActions() }
    }
}
