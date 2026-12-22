import AppKit
import SwiftUI

func fieldLabel(_ name: String) -> String {
    if name == "UserName" { return "Username" }
    return CreditCard.fields.first { $0.key == name }?.label ?? name
}

struct EntryIcon: View {
    @ObservedObject var model: VaultModel
    let icon: UInt32
    let custom: String?
    var size: CGFloat = 48
    var body: some View {
        Group {
            if let custom, let image = model.iconImage(custom) {
                Image(nsImage: image).resizable().interpolation(.high).scaledToFit().padding(size * 0.14)
            } else {
                Image(systemName: StandardIcons.symbol(icon)).font(.system(size: size * 0.42)).foregroundStyle(.teal)
            }
        }
        .frame(width: size, height: size)
        .background(.teal.opacity(0.12), in: RoundedRectangle(cornerRadius: size / 4))
        .accessibilityLabel(custom == nil ? StandardIcons.name(icon) : "Custom icon")
    }
}

struct StrengthMeter: View {
    let bits: Double
    var body: some View {
        let label = passwordStrength(bits: bits)
        let color: Color = bits >= 80 ? .green : bits >= 40 ? .orange : .red
        HStack(spacing: 8) {
            ProgressView(value: min(bits, 120), total: 120).tint(color)
            Text("\(label) · \(Int(bits.rounded())) bits").font(.caption).foregroundStyle(.secondary)
                .fixedSize()
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Password strength \(label)")
    }
}

struct DetailView: View {
    @ObservedObject var model: VaultModel
    let item: EntryDetail
    private var card: Bool { item.template == CreditCard.template }
    private var deleted: Bool { model.inside(item.row.groupId) }
    private var canChange: Bool { model.editable && !deleted }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                HStack(spacing: 14) {
                    Button {
                        model.showIconPicker = true
                    } label: {
                        EntryIcon(model: model, icon: item.row.icon, custom: item.row.customIcon)
                    }.buttonStyle(.plain).disabled(!canChange).help(canChange ? "Change icon" : "")
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 6) {
                            Text(item.row.title.isEmpty ? "Untitled" : item.row.title)
                                .font(.title2.weight(.semibold)).textSelection(.enabled)
                            if !item.row.title.isEmpty { copyButton("Title", label: "Copy title") }
                        }
                        HStack(spacing: 10) {
                            if let group = model.groups.first(where: { $0.id == item.row.groupId }) {
                                Label(group.name, systemImage: "folder")
                            }
                            if card { Label("Credit card", systemImage: "creditcard") }
                        }.foregroundStyle(.secondary).font(.callout)
                    }
                }
                HStack {
                    Button("History (\(item.historyCount))") { model.openHistory() }
                        .disabled(item.historyCount == 0)
                    Spacer()
                    if model.editable {
                        if !deleted { Button("Edit") { model.beginEntry(item) } }
                        Menu {
                            if !deleted {
                                Button("Change Icon…") { model.showIconPicker = true }
                                Button("Add Attachment…") { model.chooseAttachment() }
                                Divider()
                            }
                            ObjectActions(
                                model: model, id: item.row.id, isGroup: false, parent: item.row.groupId)
                        } label: {
                            Image(systemName: "ellipsis.circle")
                        }.menuStyle(.borderlessButton).fixedSize().accessibilityLabel("Entry actions")
                    }
                    Button {
                        model.selectEntry(nil)
                    } label: {
                        Image(systemName: "xmark")
                    }.buttonStyle(.borderless).accessibilityLabel("Close details").help("Close details")
                }
                if let working = model.working { ProgressView(working).controlSize(.small) }
                if card { section(item.fields.filter { CreditCard.keys.contains($0.name) }, title: "Card") }
                section(item.fields.filter { !card || !CreditCard.keys.contains($0.name) }, title: nil)
                attachments
            }.padding(26).frame(maxWidth: .infinity, alignment: .leading)
        }.frame(minWidth: 340)
            .sheet(isPresented: $model.showHistory) { HistoryView(model: model, item: item) }
            .sheet(isPresented: $model.showIconPicker) { IconPickerView(model: model, item: item) }
    }

    private func ordered(_ fields: [DisplayField]) -> [DisplayField] {
        guard card else { return fields }
        let order = CreditCard.fields.map(\.key)
        return fields.sorted { (order.firstIndex(of: $0.name) ?? 99) < (order.firstIndex(of: $1.name) ?? 99) }
    }

    @ViewBuilder private func section(_ fields: [DisplayField], title: String?) -> some View {
        if !fields.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                if let title { Text(title).font(.headline) }
                VStack(spacing: 0) {
                    ForEach(ordered(fields), id: \.name) { field in
                        if field.name != ordered(fields).first?.name { Divider().padding(.leading, 16) }
                        row(field)
                    }
                }
                .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(.quaternary))
            }
        }
    }

    private func copyButton(_ name: String, label: String) -> some View {
        Button {
            model.copyField(name)
        } label: {
            Image(systemName: model.copied == name ? "checkmark" : "doc.on.doc").frame(width: 22, height: 22)
        }.buttonStyle(.borderless).accessibilityLabel(label)
    }

    private func value(_ field: DisplayField) -> some View {
        Group {
            if let value = field.value {
                if field.name == "URL", let link = verifiedLink(value) {
                    Link(value, destination: link).help("Open \(link.host ?? "") in the browser")
                } else {
                    Text(verbatim: value).textSelection(.enabled)
                }
            } else if let shown = model.revealed, shown.name == field.name {
                let text = card && field.name == "Card Number" ? CreditCard.formatNumber(shown.value) : shown.value
                Text(verbatim: text.isEmpty ? "(empty)" : text)
                    .font(.system(.body, design: .monospaced)).privacySensitive()
            } else {
                Text("••••••••••").tracking(1).accessibilityLabel("Hidden")
            }
        }
    }

    private func row(_ field: DisplayField) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 5) {
                    if isEmailField(field.name) { Image(systemName: "envelope") }
                    Text(fieldLabel(field.name))
                }.foregroundStyle(.secondary).font(.callout)
                value(field)
                if card, let note = field.value.flatMap({ CreditCard.warning(field.name, $0) }) {
                    Label(note, systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange)
                }
            }
            Spacer(minLength: 8)
            if field.name == "URL", field.value.flatMap(verifiedLink) != nil {
                Button {
                    model.openLink()
                } label: {
                    Image(systemName: "arrow.up.forward.app").frame(width: 22, height: 22)
                }.buttonStyle(.borderless).accessibilityLabel("Open in browser").help("Open in browser")
            }
            copyButton(field.name, label: "Copy \(fieldLabel(field.name))")
                .help(field.value == nil ? "Copy; cleared from the clipboard later" : "Copy")
            if field.value == nil {
                let visible = model.revealed?.name == field.name
                Button {
                    model.toggle(field.name)
                } label: {
                    Image(systemName: visible ? "eye.slash" : "eye").frame(width: 22, height: 22)
                }.buttonStyle(.borderless)
                    .accessibilityLabel(visible ? "Hide field" : "Reveal field")
                    .help(visible ? "Hide" : "Reveal")
            }
        }.padding(.horizontal, 16).padding(.vertical, 13)
    }

    @ViewBuilder private var attachments: some View {
        if !item.attachments.isEmpty || canChange {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("Attachments").font(.headline)
                    Spacer()
                    if canChange {
                        Button("Add…") { model.chooseAttachment() }.disabled(model.working != nil)
                    }
                }
                ForEach(item.attachments, id: \.name) { file in
                    HStack {
                        Image(systemName: "paperclip").foregroundStyle(.secondary)
                        Text(verbatim: file.name).lineLimit(1).truncationMode(.middle)
                        Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: file.size), countStyle: .file))
                            .foregroundStyle(.secondary).font(.callout)
                        Spacer()
                        Button {
                            model.previewAttachment(file.name)
                        } label: {
                            Image(systemName: "eye")
                        }.buttonStyle(.borderless).help("Quick Look").accessibilityLabel("Quick Look \(file.name)")
                        Menu {
                            Button("Quick Look") { model.previewAttachment(file.name) }
                            Button("Export…") { model.chooseExport(file.name) }
                            if canChange {
                                Divider()
                                Button("Rename…") { model.promptRenameAttachment(file.name) }
                                Button("Delete…", role: .destructive) { model.removeAttachment(file.name) }
                            }
                        } label: {
                            Image(systemName: "ellipsis.circle")
                        }.menuStyle(.borderlessButton).fixedSize()
                    }
                    .padding(.horizontal, 14).padding(.vertical, 9)
                    .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 9))
                }
                if item.attachments.isEmpty {
                    Text("No attachments").foregroundStyle(.secondary).font(.callout)
                }
            }
        }
    }
}

struct HistoryView: View {
    @ObservedObject var model: VaultModel
    let item: EntryDetail
    @State private var selected: UInt32?
    @Environment(\.dismiss) var dismiss

    private func date(_ ms: Int64?) -> String {
        ms.map { Date(timeIntervalSince1970: Double($0) / 1000).formatted(date: .abbreviated, time: .shortened) }
            ?? "Unknown date"
    }

    private func shown(_ change: HistoryChange, _ value: String?) -> String {
        guard let value else { return "—" }
        switch change.kind {
        case .field: return change.secret ? "••••••••" : value
        case .attachment:
            return ByteCountFormatter.string(fromByteCount: Int64(value) ?? 0, countStyle: .file)
        case .icon:
            if value == "custom" { return "Custom icon" }
            return StandardIcons.name(UInt32(value.dropFirst("standard:".count)) ?? 0)
        }
    }

    var body: some View {
        let current = model.versions.first { $0.index == selected } ?? model.versions.first
        VStack(alignment: .leading, spacing: 14) {
            Text("History of \(item.row.title.isEmpty ? "Untitled" : item.row.title)").font(.title2.bold())
            Text("Each version is compared with the current entry. Protected values are never shown.")
                .foregroundStyle(.secondary)
            HStack(alignment: .top, spacing: 16) {
                List(model.versions, id: \.index, selection: $selected) { version in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(date(version.modifiedMs))
                        Text(version.title.isEmpty ? "Untitled" : version.title).font(.caption)
                            .foregroundStyle(.secondary)
                    }.tag(version.index)
                }.frame(width: 210)
                VStack(alignment: .leading, spacing: 10) {
                    if let current {
                        if current.changes.isEmpty {
                            Text("Same as the current entry.").foregroundStyle(.secondary)
                        } else {
                            Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 8) {
                                GridRow {
                                    Text("Field").bold()
                                    Text("This version").bold()
                                    Text("Current").bold()
                                }
                                Divider()
                                ForEach(Array(current.changes.enumerated()), id: \.offset) { _, change in
                                    GridRow {
                                        Text(change.kind == .attachment ? "Attachment: \(change.name)" : fieldLabel(change.name))
                                        Text(verbatim: shown(change, change.before)).lineLimit(3)
                                        Text(verbatim: shown(change, change.after)).lineLimit(3)
                                    }
                                }
                            }
                        }
                        Spacer()
                        if model.editable && !model.inside(item.row.groupId) {
                            Button("Restore This Version…") { model.restoreVersion(current) }
                        }
                    }
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack {
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction).onExitCommand {dismiss()}
            }
        }
        .padding(24).frame(width: 720, height: 460)
        .onAppear { selected = model.versions.first?.index }
    }
}

struct IconPickerView: View {
    @ObservedObject var model: VaultModel
    let item: EntryDetail
    @Environment(\.dismiss) var dismiss
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Choose Icon").font(.title2.bold())
            Text("Standard icons are stored as a number and drawn by each app in its own style. An image is stored inside the database, up to 256 KB.")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.fixed(44), spacing: 8), count: 10), spacing: 8) {
                    ForEach(0..<StandardIcons.all.count, id: \.self) { id in
                        let chosen = item.row.customIcon == nil && item.row.icon == UInt32(id)
                        Button {
                            model.setIcon(.standard(id: UInt32(id)))
                        } label: {
                            Image(systemName: StandardIcons.all[id].symbol).font(.title3)
                                .frame(width: 40, height: 40)
                                .background(
                                    chosen ? Color.accentColor.opacity(0.25) : Color.secondary.opacity(0.08),
                                    in: RoundedRectangle(cornerRadius: 8))
                        }.buttonStyle(.plain).help(StandardIcons.all[id].name)
                            .accessibilityLabel(StandardIcons.all[id].name)
                    }
                }.padding(4)
            }.frame(height: 270)
            HStack {
                Button("Choose Image…") { model.chooseIconImage() }
                if model.canDownloadIcon {
                    Button("Download Site Icon") { model.downloadSiteIcon() }
                        .help("Sends \(verifiedLink(item.url)?.host ?? "the domain") to icon.horse")
                }
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
            }
            Text(
                model.preferences.downloadSiteIcons
                    ? "Downloading a site icon sends only the entry's domain to icon.horse."
                    : "Site icon downloads are off. Turn them on in Settings; the entry's domain is then sent to icon.horse."
            ).font(.caption).foregroundStyle(.secondary)
        }.padding(24).frame(width: 560)
    }
}

struct GeneratorView: View {
    @ObservedObject var model: VaultModel
    @Environment(\.dismiss) var dismiss
    @State private var options = PasswordOptions(
        length: 20, upper: true, lower: true, digits: true, symbols: true, excludeSimilar: true)
    @State private var candidate = ""
    @State private var problem: String?

    private func regenerate() {
        model.preferences.generator = options
        do {
            candidate = try generatePassword(options: options)
            problem = nil
        } catch {
            candidate = ""
            problem = "Select at least one character set."
        }
    }

    private func flag(_ title: String, _ path: WritableKeyPath<PasswordOptions, Bool>) -> some View {
        Toggle(title, isOn: Binding(get: { options[keyPath: path] }, set: { options[keyPath: path] = $0; regenerate() }))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Password Generator").font(.title2.bold())
            HStack {
                Text(verbatim: candidate.isEmpty ? " " : candidate).font(.system(.title3, design: .monospaced))
                    .textSelection(.enabled).privacySensitive().lineLimit(2).frame(maxWidth: .infinity, alignment: .leading)
                Button {
                    regenerate()
                } label: {
                    Image(systemName: "arrow.clockwise")
                }.help("Generate another").accessibilityLabel("Generate another")
            }.padding(12).background(.quaternary, in: RoundedRectangle(cornerRadius: 8))
            StrengthMeter(bits: optionsEntropy(options: options))
            HStack {
                Text("Length")
                Slider(
                    value: Binding(get: { Double(options.length) }, set: { options.length = UInt32($0); regenerate() }),
                    in: 4...64, step: 1)
                Text("\(options.length)").monospacedDigit().frame(width: 28)
            }
            HStack(spacing: 18) {
                flag("A–Z", \.upper)
                flag("a–z", \.lower)
                flag("0–9", \.digits)
                flag("!@#", \.symbols)
            }
            flag("Exclude similar characters (I, l, O, 0, 1)", \.excludeSimilar)
            if let problem { Text(problem).foregroundStyle(.red) }
            Text("Characters come from the system random source. The password replaces the draft's password only when you click Use Password.")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Use Password") { model.applyGenerated(candidate) }.keyboardShortcut(.defaultAction)
                    .disabled(candidate.isEmpty)
            }
        }
        .padding(24).frame(width: 470)
        .onAppear {
            options = model.preferences.generator
            if options.length > 64 { options.length = 64 }
            regenerate()
        }
        .onDisappear { candidate = "" }
    }
}

struct EditorView: View {
    @ObservedObject var model: VaultModel

    func binding(_ name: String) -> Binding<String> {
        Binding(
            get: { model.draft?.fields[name] ?? "" },
            set: { value in
                guard var draft = model.draft else { return }
                var value = value
                if draft.isCard && name == "Card Number" { value = CreditCard.numberInput(value) }
                if value.isEmpty && draft.original[name] == nil && standardFields.contains(name) {
                    draft.fields[name] = nil
                } else {
                    draft.fields[name] = value
                }
                model.draft = draft
            })
    }

    private func visible(_ draft: EntryDraft) -> [String] {
        let present = { (name: String) in draft.masked.contains(name) || !(draft.original[name] ?? "").isEmpty }
        if draft.isCard {
            return ["Title"] + CreditCard.fields.map(\.key)
                + ["UserName", "Password", "URL"].filter(present) + ["Notes"]
        }
        return standardFields
    }

    var body: some View {
        if let draft = model.draft {
            VStack(spacing: 0) {
                HStack {
                    Text(draft.id == nil ? (draft.isCard ? "New credit card" : "New entry") : "Edit entry")
                        .font(.headline)
                    Spacer()
                    Button("Close") { model.resolveDraft() }.keyboardShortcut(.cancelAction)
                    Button("Save") { model.resolveDraft(.save) }.buttonStyle(.borderedProminent)
                        .disabled(!draft.changed || draft.problem != nil)
                }.padding(16)
                Divider()
                ScrollView {
                    VStack(alignment: .leading, spacing: 15) {
                        ForEach(visible(draft), id: \.self) { name in
                            fieldEditor(draft, name)
                        }
                        Divider()
                        HStack {
                            Text("Custom fields").font(.headline)
                            Spacer()
                            Button("Add Field…") { promptField() }
                        }
                        ForEach(draft.customNames, id: \.self) { name in
                            fieldEditor(draft, name, custom: true)
                        }
                        Divider()
                        attachmentEditor(draft)
                        Text(
                            model.status?.autosave == true
                                ? "Saved entries are written to the file automatically."
                                : "Save applies this entry in memory. Then choose Save… in the toolbar to write the database to a file.")
                            .font(.callout).foregroundStyle(.secondary)
                    }.padding(20)
                }
            }.frame(minWidth: 340)
                .sheet(isPresented: $model.showGenerator) { GeneratorView(model: model) }
        }
    }

    @ViewBuilder private func attachmentEditor(_ draft: EntryDraft) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Attachments").font(.headline)
                if draft.reading > 0 { ProgressView().controlSize(.small) }
                Spacer()
                Button("Add File…") { model.chooseDraftAttachment() }.disabled(draft.reading > 0)
            }
            ForEach(draft.attachments, id: \.name) { file in
                let gone = draft.detached.contains(file.name)
                attachmentRow(file.name, file.size, note: gone ? "Deleted on Save" : nil, gone: gone) {
                    if gone {
                        Button("Undo") { model.draft?.detached.remove(file.name) }
                            .accessibilityLabel("Keep \(file.name)")
                    } else {
                        Button {
                            model.draft?.detached.insert(file.name)
                        } label: {
                            Image(systemName: "trash")
                        }.help("Delete").accessibilityLabel("Delete \(file.name)")
                    }
                }
            }
            ForEach(draft.attached, id: \.identity) { file in
                attachmentRow(file.name(), file.size(), note: "Added on Save", gone: false) {
                    Button {
                        model.draft?.attached.removeAll { $0 === file }
                    } label: {
                        Image(systemName: "xmark.circle")
                    }.help("Do not add").accessibilityLabel("Do not add \(file.name())")
                }
            }
            if draft.attachments.isEmpty && draft.attached.isEmpty && draft.reading == 0 {
                Text("No attachments").foregroundStyle(.secondary).font(.callout)
            }
        }
    }

    private func attachmentRow<Action: View>(
        _ name: String, _ size: UInt64, note: String?, gone: Bool, @ViewBuilder action: () -> Action
    ) -> some View {
        HStack {
            Image(systemName: "paperclip").foregroundStyle(.secondary)
            Text(verbatim: name).strikethrough(gone).lineLimit(1).truncationMode(.middle)
            Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: size), countStyle: .file))
                .foregroundStyle(.secondary).font(.callout)
            Spacer()
            if let note { Text(note).font(.caption).foregroundStyle(.secondary) }
            action().buttonStyle(.borderless)
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 9))
    }

    @ViewBuilder private func fieldEditor(_ draft: EntryDraft, _ name: String, custom: Bool = false) -> some View {
        let secret = draft.protected.contains(name) || name == "Password"
            || (draft.isCard && CreditCard.fields.contains { $0.key == name && $0.secret })
        VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(fieldLabel(name)).foregroundStyle(.secondary)
                if custom {
                    Spacer()
                    Menu {
                        Button(draft.protected.contains(name) ? "Unprotect" : "Protect") {
                            if model.draft?.protected.remove(name) == nil { model.draft?.protected.insert(name) }
                        }
                        Button("Rename…") { promptField(renaming: name) }
                        Button("Remove", role: .destructive) { model.draft?.removeField(name) }
                    } label: {
                        Image(systemName: draft.protected.contains(name) ? "lock.fill" : "ellipsis.circle")
                    }.menuStyle(.borderlessButton).fixedSize().accessibilityLabel("Field actions for \(name)")
                }
            }
            if draft.masked.contains(name) && draft.id != nil {
                SecretField(
                    model: model, id: "edit." + name, title: fieldLabel(name), text: binding(name),
                    prompt: "Leave blank to keep unchanged")
                Toggle(
                    "Clear value",
                    isOn: Binding(
                        get: { model.draft?.fields[name] == "" },
                        set: { flag in model.draft?.fields[name] = flag ? "" : nil })
                ).font(.caption)
            } else if secret {
                HStack {
                    SecretField(
                        model: model, id: "edit." + name, title: fieldLabel(name), text: binding(name),
                        prompt: CreditCard.fields.first { $0.key == name }?.placeholder ?? "")
                    if name == "Password" {
                        Button {
                            model.showGenerator = true
                        } label: {
                            Image(systemName: "dice")
                        }.help("Generate a password").accessibilityLabel("Generate a password")
                    }
                }
            } else if name == "Notes" {
                TextEditor(text: binding(name)).frame(minHeight: 90).border(.quaternary)
            } else {
                TextField(
                    CreditCard.fields.first { $0.key == name }?.placeholder ?? fieldLabel(name), text: binding(name),
                    axis: .vertical
                ).lineLimit(1...5)
                    .onSubmit {
                        if draft.isCard, name == "Expiry Date", let value = model.draft?.fields[name],
                            let normal = CreditCard.normalizeExpiry(value)
                        {
                            model.draft?.fields[name] = normal
                        }
                    }
            }
            if name == "Password" && draft.masked.contains(name) && draft.id != nil {
                Button("Generate…") { model.showGenerator = true }.font(.caption)
            }
            if name == "Password", let typed = draft.fields[name], !typed.isEmpty {
                StrengthMeter(bits: passwordEntropy(password: typed))
            }
            if draft.isCard, let value = draft.fields[name] {
                if let error = CreditCard.error(name, value) {
                    Text(error).font(.caption).foregroundStyle(.red)
                } else if let note = CreditCard.warning(name, value) {
                    Text(note).font(.caption).foregroundStyle(.orange)
                }
            }
        }.textFieldStyle(.roundedBorder)
    }

    private func promptField(renaming old: String? = nil) {
        guard let draft = model.draft else { return }
        let prompt = NSAlert()
        prompt.messageText = old == nil ? "Add Field" : "Rename Field"
        let stack = NSStackView(frame: NSRect(x: 0, y: 0, width: 280, height: 52))
        stack.orientation = .vertical
        stack.alignment = .leading
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 24))
        field.stringValue = old ?? ""
        field.placeholderString = "Field name"
        let protect = NSButton(checkboxWithTitle: "Protect value", target: nil, action: nil)
        stack.addArrangedSubview(field)
        if old == nil { stack.addArrangedSubview(protect) }
        field.widthAnchor.constraint(equalToConstant: 280).isActive = true
        prompt.accessoryView = stack
        prompt.window.initialFirstResponder = field
        prompt.addButton(withTitle: old == nil ? "Add" : "Rename")
        prompt.addButton(withTitle: "Cancel")
        guard prompt.runModal() == .alertFirstButtonReturn else { return }
        let name = field.stringValue
        if let problem = draft.nameProblem(name, renaming: old) {
            model.error = problem
            return
        }
        if let old {
            _ = model.draft?.renameField(old, to: name)
        } else {
            _ = model.draft?.addField(name, protected: protect.state == .on)
        }
    }
}
