import AppKit
import UniformTypeIdentifiers

let standardFields = ["Title", "UserName", "Password", "URL", "Notes"]

/// An entry being edited. Values Swift never received (protected fields)
/// are absent until typed; a blank one keeps the stored value.
struct EntryDraft {
    let id: String?
    let parent: String
    /// `credit-card:v1` for a card. Set on a new entry only.
    var template: String?
    var original: [String: String]
    var masked: Set<String>
    var fields: [String: String]
    /// Protection as the entry has it now, for the names as they are now.
    var baseline: [String: Bool]
    var protected: Set<String>
    /// Names that exist in the entry, followed through renames.
    var existing: Set<String>
    var removed: Set<String> = []
    var renamed: [String: String] = [:]
    /// Attachments the entry has, and those of them to delete.
    var attachments: [AttachmentInfo] = []
    var detached: Set<String> = []
    /// Files to add. Rust holds their bytes until the draft is gone.
    var attached: [AttachmentFile] = []
    /// Files still being read.
    var reading = 0
    /// Tells a late file which draft it was chosen for.
    let token = UUID()

    init(
        id: String?, parent: String, template: String? = nil, original: [String: String],
        masked: Set<String>, fields: [String: String]
    ) {
        self.id = id
        self.parent = parent
        self.template = template
        self.original = original
        self.masked = masked
        self.fields = fields
        let names = Set(original.keys).union(masked)
        existing = id == nil ? [] : names
        baseline = id == nil ? [:] : Dictionary(uniqueKeysWithValues: names.map { ($0, masked.contains($0)) })
        protected = masked
    }

    var isCard: Bool { template == CreditCard.template }
    var names: Set<String> { Set(fields.keys).union(original.keys).union(masked) }
    var customNames: [String] {
        names.subtracting(standardFields).subtracting(isCard ? CreditCard.keys : [])
            .sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }
    var changes: [String: String] { fields.filter { original[$0.key] != $0.value } }
    /// Fields whose protection differs from the entry; every new field.
    var protection: [String: Bool] {
        var result: [String: Bool] = [:]
        for name in names where !standardFields.contains(name) {
            let wanted = protected.contains(name)
            if baseline[name] != wanted { result[name] = wanted }
        }
        return result
    }
    var changed: Bool {
        !changes.isEmpty || !removed.isEmpty || !renamed.isEmpty || !protection.isEmpty
            || (id == nil && template != nil) || !detached.isEmpty || !attached.isEmpty || reading > 0
    }
    var entryChanges: EntryChanges {
        EntryChanges(
            fields: changes, removed: removed.sorted(), renamed: renamed, protection: protection,
            template: id == nil ? template : nil, detached: detached.sorted(), attached: attached)
    }
    /// Names a new file must not take.
    var attachmentNames: [String] {
        attachments.map(\.name).filter { !detached.contains($0) } + attached.map { $0.name() }
    }
    /// What keeps the entry from being saved.
    var problem: String? {
        if reading > 0 { return "Wait until the attachment is read, then save again." }
        guard isCard else { return nil }
        return CreditCard.fields.lazy.compactMap { CreditCard.error($0.key, self.fields[$0.key] ?? "") }.first
    }

    /// Why a field name cannot be used, or nil.
    func nameProblem(_ name: String, renaming old: String? = nil) -> String? {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed != name { return "Enter a name without leading or trailing spaces." }
        if standardFields.contains(where: { $0.caseInsensitiveCompare(name) == .orderedSame }) {
            return "\(name) is a standard field."
        }
        if names.contains(where: { $0 != old && $0.caseInsensitiveCompare(name) == .orderedSame }) {
            return "A field named \(name) already exists."
        }
        return nil
    }

    mutating func addField(_ name: String, protected secret: Bool) -> Bool {
        guard nameProblem(name) == nil else { return false }
        fields[name] = ""
        if secret { protected.insert(name) }
        return true
    }

    mutating func removeField(_ name: String) {
        guard !standardFields.contains(name) else { return }
        if existing.contains(name) {
            if let old = renamed.first(where: { $0.value == name })?.key {
                renamed[old] = nil
                removed.insert(old)
            } else {
                removed.insert(name)
            }
            existing.remove(name)
        }
        fields[name] = nil
        original[name] = nil
        masked.remove(name)
        protected.remove(name)
        baseline[name] = nil
    }

    mutating func renameField(_ old: String, to new: String) -> Bool {
        guard old != new, !standardFields.contains(old), names.contains(old),
            nameProblem(new, renaming: old) == nil
        else { return old == new }
        if existing.contains(old) {
            if let first = renamed.first(where: { $0.value == old })?.key {
                renamed[first] = first == new ? nil : new
            } else {
                renamed[old] = new
            }
            existing.remove(old)
            existing.insert(new)
        }
        if let value = fields.removeValue(forKey: old) { fields[new] = value }
        if let value = original.removeValue(forKey: old) { original[new] = value }
        if masked.remove(old) != nil { masked.insert(new) }
        if protected.remove(old) != nil { protected.insert(new) }
        baseline[new] = baseline.removeValue(forKey: old)
        return true
    }
}

extension AttachmentFile {
    /// Two files in a draft may have one name.
    var identity: ObjectIdentifier { ObjectIdentifier(self) }
}

extension VaultModel {
    static let largeAttachment: Int64 = 10 * 1024 * 1024

    func ask(_ title: String, _ text: String, _ action: String, destructive: Bool = false) -> Bool {
        if let confirm { return confirm(title, text) }
        let prompt = NSAlert()
        prompt.messageText = title
        prompt.informativeText = text
        prompt.addButton(withTitle: action).hasDestructiveAction = destructive
        prompt.addButton(withTitle: "Cancel")
        return prompt.runModal() == .alertFirstButtonReturn
    }

    /// The selected entry, if it may change now.
    private var changeable: EntryDetail? {
        guard editable, let item = detail, !inside(item.row.groupId), draft == nil else { return nil }
        return item
    }

    private func report(_ error: Error, _ messages: [VaultError: String] = [:]) {
        self.error = (error as? VaultError).flatMap { messages[$0] } ?? Self.message(error)
    }

    func beginCard() {
        guard editable, !loading, let parent = parentID, !inside(parent), resolveDraft(), allowEditing() else {
            return
        }
        conceal()
        var values = ["Title": "New credit card", "UserName": ""]
        for field in CreditCard.fields { values[field.key] = "" }
        var start = EntryDraft(
            id: nil, parent: parent, template: CreditCard.template, original: [:],
            masked: Set(CreditCard.fields.filter(\.secret).map(\.key)), fields: values)
        start.protected = start.masked
        draft = start
    }

    func applyGenerated(_ password: String) {
        draft?.fields["Password"] = password
        showGenerator = false
    }

    func openLink() {
        guard !covered, let url = detail.flatMap({ verifiedLink($0.url) }) else { return }
        NSWorkspace.shared.open(url)
    }

    // MARK: History

    func openHistory() {
        guard let reader = session, let id = detail?.row.id, resolveDraft() else { return }
        conceal()
        featureTask = Task { [weak self] in
            do {
                let list = try await Task.detached { try reader.history(entryId: id) }.value
                guard let self, self.session === reader, self.entryID == id, !self.covered else { return }
                self.versions = list
                self.showHistory = true
            } catch {
                guard let self, self.session === reader else { return }
                self.report(error)
            }
        }
    }

    func restoreVersion(_ version: HistoryVersion) {
        guard let item = changeable, let session, allowEditing() else { return }
        let date = version.modifiedMs.map {
            Date(timeIntervalSince1970: Double($0) / 1000).formatted(date: .abbreviated, time: .shortened)
        }
        guard
            ask(
                "Restore this version?",
                "The entry gets the fields, attachments and icon it had\(date.map { " on \($0)" } ?? ""). Its current state is kept as the newest history version.",
                "Restore")
        else { return }
        do {
            try session.restoreVersion(entryId: item.row.id, index: version.index)
            showHistory = false
            versions = []
            changed(group: item.row.groupId, entry: item.row.id)
        } catch { report(error) }
    }

    // MARK: Attachments

    func chooseAttachment() {
        guard changeable != nil, allowEditing() else { return }
        let panel = NSOpenPanel()
        panel.title = "Add Attachment"
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let url = panel.url else { return }
        addAttachment(from: url)
    }

    /// The size is checked before a byte is read: a large file is added only
    /// once confirmed.
    private func attachable(_ url: URL) -> Bool {
        guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
            values.isRegularFile == true
        else {
            error = "Choose a file to attach."
            return false
        }
        let size = Int64(values.fileSize ?? 0)
        if size > Self.largeAttachment {
            let text = ByteCountFormatter.string(fromByteCount: size, countStyle: .file)
            return ask(
                "Attach a large file?",
                "\(url.lastPathComponent) is \(text). Attachments are stored inside the database: every save encrypts them again and every backup and history version keeps a copy.",
                "Attach")
        }
        return true
    }

    func addAttachment(from url: URL) {
        guard let item = changeable, let reader = session, allowEditing(), attachable(url) else { return }
        let id = item.row.id
        let work = beginWork("Adding attachment…")
        featureTask = Task { [weak self] in
            do {
                _ = try await Task.detached(priority: .userInitiated) {
                    try reader.addAttachment(entryId: id, name: url.lastPathComponent, path: url.path)
                }.value
                self?.endWork(work)
                guard let self, self.session === reader else { return }
                self.changed(group: item.row.groupId, entry: id)
            } catch {
                self?.endWork(work)
                guard let self, self.session === reader else { return }
                self.report(error, [.Invalid: "This file name cannot be used for an attachment."])
            }
        }
    }

    /// The editor's button: the file joins the draft, not the entry.
    func chooseDraftAttachment() {
        guard draft != nil else { return }
        let panel = NSOpenPanel()
        panel.title = "Add Attachment"
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let url = panel.url else { return }
        attachToDraft(from: url)
    }

    /// Reads the file now, so what is saved is what was chosen.
    func attachToDraft(from url: URL) {
        guard let token = draft?.token, let reader = session, attachable(url), draft?.token == token else { return }
        let taken = draft?.attachmentNames ?? []
        draft?.reading += 1
        featureTask = Task { [weak self] in
            let result = await Task.detached(priority: .userInitiated) {
                Result { try AttachmentFile.read(path: url.path, taken: taken) }
            }.value
            guard let self, self.session === reader, self.draft?.token == token else { return }
            self.draft?.reading -= 1
            switch result {
            case .success(let file): self.draft?.attached.append(file)
            case .failure(let error):
                self.report(
                    error,
                    [
                        .Invalid: "This file name cannot be used for an attachment.",
                        .Access: "Could not read \(url.lastPathComponent).",
                    ])
            }
        }
    }

    func promptRenameAttachment(_ name: String) {
        guard changeable != nil, allowEditing() else { return }
        let prompt = NSAlert()
        prompt.messageText = "Rename Attachment"
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 26))
        field.stringValue = name
        prompt.accessoryView = field
        prompt.window.initialFirstResponder = field
        prompt.addButton(withTitle: "Rename")
        prompt.addButton(withTitle: "Cancel")
        guard prompt.runModal() == .alertFirstButtonReturn else { return }
        renameAttachment(name, to: field.stringValue)
    }

    func renameAttachment(_ name: String, to new: String) {
        guard let item = changeable, let session, name != new, allowEditing() else { return }
        do {
            try session.renameAttachment(entryId: item.row.id, old: name, new: new)
            changed(group: item.row.groupId, entry: item.row.id)
        } catch {
            report(
                error,
                [
                    .Exists: "Another attachment of this entry is already named \(new).",
                    .Invalid: "Use a name of up to 255 characters without / or \\.",
                ])
        }
    }

    func removeAttachment(_ name: String) {
        guard let item = changeable, let session, allowEditing(),
            ask(
                "Delete \(name)?", "The attachment stays in the entry's history and can be restored from there.",
                "Delete", destructive: true)
        else { return }
        do {
            try session.removeAttachment(entryId: item.row.id, name: name)
            changed(group: item.row.groupId, entry: item.row.id)
        } catch { report(error) }
    }

    func chooseExport(_ name: String) {
        let panel = NSSavePanel()
        panel.title = "Export Attachment"
        panel.message = "The exported file is not encrypted."
        panel.nameFieldStringValue = name
        guard panel.runModal() == .OK, let url = panel.url else { return }
        exportAttachment(name, to: url)
    }

    func exportAttachment(_ name: String, to url: URL) {
        guard let reader = session, let id = detail?.row.id, !covered else { return }
        let keep = preferences.keyFiles + sessionKeys + (keyFile.map { [$0.path] } ?? [])
        featureTask = Task { [weak self] in
            do {
                try await Task.detached {
                    try reader.exportAttachment(entryId: id, name: name, path: url.path, keep: keep)
                }.value
            } catch {
                guard let self, self.session === reader else { return }
                self.report(
                    error,
                    [
                        .Access: "Could not write \(url.lastPathComponent). Check the folder and permissions.",
                        .Invalid:
                            "\(url.lastPathComponent) belongs to the open database, its backups or a key file. "
                            + "Nothing was replaced. Choose another name or folder.",
                    ])
            }
        }
    }

    /// Quick Look. A result that arrives after a lock, or for another entry,
    /// is removed instead of shown.
    func previewAttachment(_ name: String) {
        guard let reader = session, let id = detail?.row.id, !covered else { return }
        let root = preview.root
        featureTask = Task { [weak self] in
            do {
                let path = try await Task.detached(priority: .userInitiated) {
                    try reader.previewAttachment(entryId: id, name: name, root: root.path)
                }.value
                guard let self, self.session === reader, self.entryID == id, !self.covered, !Task.isCancelled else {
                    try? discardPreview(root: root.path, file: path)
                    return
                }
                self.preview.show(URL(fileURLWithPath: path))
            } catch {
                guard let self, self.session === reader else { return }
                self.report(error)
            }
        }
    }

    // MARK: Icons

    /// A custom icon from this session, loaded on first use.
    func iconImage(_ id: String) -> NSImage? {
        if let image = iconImages[id] { return image }
        // While a file opens, a view of the previous session may still ask.
        guard info != nil, let reader = session, !iconLoads.contains(id) else { return nil }
        iconLoads.insert(id)
        Task { [weak self] in
            var data: Data?
            do {
                data = try await Task.detached { try reader.customIcon(iconId: id) }.value
            } catch {
                guard let self, self.session === reader else { return }
                // Only a missing icon is final. Another failure is not kept,
                // so the next drawing asks again.
                guard (error as? VaultError) == .NotFound else {
                    self.iconLoads.remove(id)
                    return
                }
            }
            guard let self, self.session === reader else { return }
            self.iconImages[id] = data.flatMap(NSImage.init(data:)) ?? NSImage(systemSymbolName: "questionmark.square", accessibilityDescription: nil)
        }
        return nil
    }

    func setIcon(_ choice: IconChoice) {
        guard let item = changeable, let session, allowEditing() else { return }
        do {
            _ = try session.setIcon(entryId: item.row.id, choice: choice)
            showIconPicker = false
            changed(group: item.row.groupId, entry: item.row.id)
        } catch {
            report(
                error,
                [.Invalid: "This file is not a supported image (PNG, JPEG, GIF, WebP, BMP, ICO or SVG) under 256 KB."])
        }
    }

    func chooseIconImage() {
        let panel = NSOpenPanel()
        panel.title = "Choose Icon Image"
        panel.allowedContentTypes = [.image]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        setIconImage(from: url)
    }

    /// An icon is stored inside the database, so its size is checked before
    /// the file is read.
    func setIconImage(from url: URL) {
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0
        guard size <= FaviconLoader.limit else {
            error = "That image is \(size / 1024) KB. An icon is stored inside the database, so pick one under 256 KB."
            return
        }
        guard let data = try? Data(contentsOf: url) else {
            error = Self.message(VaultError.Access)
            return
        }
        setIcon(.image(data: data, name: nil))
    }

    var canDownloadIcon: Bool {
        preferences.downloadSiteIcons && detail.flatMap { verifiedLink($0.url)?.host } != nil
    }

    func downloadSiteIcon() {
        guard let item = changeable, let reader = session, preferences.downloadSiteIcons,
            let host = verifiedLink(item.url)?.host?.lowercased(), allowEditing()
        else { return }
        faviconTask?.cancel()
        let work = beginWork("Downloading icon…")
        let loader = favicons
        faviconTask = Task { [weak self] in
            do {
                let data = try await loader.fetch(domain: host)
                self?.endWork(work)
                // The answer is for this entry with this address, and only
                // while icons may be downloaded.
                guard let self, !Task.isCancelled, self.session === reader, !self.covered,
                    self.preferences.downloadSiteIcons, let now = self.detail, self.entryID == item.row.id,
                    now.row.id == item.row.id, verifiedLink(now.url)?.host?.lowercased() == host
                else { return }
                self.setIcon(.image(data: data, name: host))
            } catch {
                self?.endWork(work)
                guard let self, !Task.isCancelled, self.session === reader, self.entryID == item.row.id
                else { return }
                self.error = "Could not download an icon for this site."
            }
        }
    }

    /// Everything of this section that holds vault data, on lock.
    func dropEntryFeatures() {
        featureTask?.cancel()
        faviconTask?.cancel()
        preview.close()
        iconImages = [:]
        iconLoads = []
        versions = []
        showHistory = false
        showIconPicker = false
        showGenerator = false
        endWork()
    }
}
