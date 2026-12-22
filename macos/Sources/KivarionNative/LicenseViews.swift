import AppKit
import SwiftUI

/// Something linked into the app, with the notice that has to travel with it.
/// scripts/licenses.py writes the list while the app is being built.
struct Component: Decodable, Identifiable, Hashable {
    let name: String
    let version: String
    let license: String
    let url: URL
    let text: String

    var id: String { "\(name) \(version)" }

    static func load(_ file: URL) throws -> [Component] {
        try JSONDecoder().decode([Component].self, from: Data(contentsOf: file))
    }

    /// Empty in tests and `swift run`, which have no app bundle.
    static func bundled() -> [Component] {
        guard let file = Bundle.main.url(forResource: "Licenses", withExtension: "json") else { return [] }
        return (try? load(file)) ?? []
    }
}

enum AboutText {
    static let source = URL(string: "https://github.com/w512/Kivarion")!

    static var credits: NSAttributedString {
        let center = NSMutableParagraphStyle()
        center.alignment = .center
        let base: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
            .foregroundColor: NSColor.labelColor, .paragraphStyle: center,
        ]
        let text = NSMutableAttributedString(
            string: "A password manager for KeePass .kdbx files.\n"
                + "Free software under the GNU General Public License, version 3, without any warranty.\n",
            attributes: base)
        text.append(
            NSAttributedString(
                string: "Source code", attributes: base.merging([.link: source]) { $1 }))
        return text
    }
}

struct LicensesView: View {
    let components: [Component]
    @State private var selection: Component.ID?

    private var selected: Component? {
        components.first { $0.id == selection } ?? components.first
    }

    var body: some View {
        if let selected {
            HSplitView {
                List(components, selection: $selection) { item in
                    VStack(alignment: .leading, spacing: 1) {
                        Text(item.name)
                        Text("\(item.version) · \(item.license)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                    .accessibilityElement(children: .combine)
                }
                .frame(minWidth: 180, idealWidth: 240, maxWidth: 320)
                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .firstTextBaseline) {
                        Text("\(selected.name) \(selected.version)").font(.headline)
                            .accessibilityAddTraits(.isHeader)
                        Spacer()
                        Link("Website", destination: selected.url).help(selected.url.absoluteString)
                    }
                    LicenseText(text: selected.text)
                }
                .padding(12)
                .frame(minWidth: 380, maxWidth: .infinity, maxHeight: .infinity)
            }
            .onAppear { selection = selection ?? components.first?.id }
        } else {
            Text("The license list is part of the packaged app.")
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

/// Some notices run to a hundred kilobytes, too much for a SwiftUI Text.
private struct LicenseText: NSViewRepresentable {
    let text: String

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        if let view = scroll.documentView as? NSTextView {
            view.isEditable = false
            view.font = .monospacedSystemFont(ofSize: 11, weight: .regular)
            view.textContainerInset = NSSize(width: 6, height: 6)
            view.setAccessibilityLabel("License text")
        }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? NSTextView, view.string != text else { return }
        view.string = text
        view.scroll(.zero)
    }
}
