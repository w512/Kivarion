import AppKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor
final class VaultModel: ObservableObject {
    @Published private(set) var file: URL?
    @Published var keyFile: URL?
    @Published var password = ""
    /// Password fields shown as text while they are being typed.
    @Published var shownSecrets: Set<String> = []
    @Published var opening = false
    @Published var error: String?
    @Published private(set) var info: VaultInfo?
    @Published var groups: [GroupRow] = []
    @Published var groupID: String?
    @Published private(set) var query = ""
    @Published private(set) var rows: [EntryRow] = []
    @Published private(set) var loading = false
    @Published private(set) var entryID: String?
    @Published private(set) var detail: EntryDetail?
    @Published private(set) var revealed: (name: String, value: String)?
    var draftDecision: (() -> DraftDecision)?
    var convertDecision: (() -> ConvertDecision)?
    @Published var draft: EntryDraft?
    @Published var creating = false
    @Published var layoutRevision = 0
    @Published var resetting = false
    @Published var showSettings = false
    @Published private(set) var saving = false
    /// The Rust write queue as last reported. Swift only displays it.
    @Published var status: SaveStatus?
    /// Waiting for the queue before a lock or quit, or a reload/restore.
    @Published var busy: String?
    @Published var showRestore = false
    @Published var showKeyChange = false
    var statusTask: Task<Void, Never>?
    /// Work that is only correct once the file holds a given revision.
    var afterSave: [(revision: UInt64, action: () -> Void)] = []
    /// Key files named in this session, which an export must not replace.
    var sessionKeys: Set<String> = []
    /// Called once the file is written with new credentials. Keychain and
    /// key file bindings attach here; nothing is updated before success.
    var credentialsSaved: ((URL, Bool) -> Void)?
    var exitDecision: (() -> ExitDecision)?
    var confirm: ((String, String) -> Bool)?
    private(set) var copyTask: Task<Void, Never>?
    private(set) var newName = "Database"
    @Published var focusSearch = 0
    private var selectionBeforeSearch: String?
    private(set) var session: VaultSession?
    /// Nil when this copy cannot update itself.
    var updates: (any Updates)?
    let preferences: Preferences
    let biometrics: BiometricStore
    let clipboard: SecretClipboard
    /// Data is hidden: a lock or exit is under way.
    @Published var covered = false
    /// Touch ID for the selected file: offered and, after a password unlock,
    /// saved.
    @Published var touchIDEnabled = false
    @Published private(set) var touchIDAvailable = false
    @Published var notice: RecoveryNotice?
    @Published var copied: String?
    /// The lock, close or quit being carried out; one at a time.
    var exiting: ExitKind?
    var exitDone: [(Bool) -> Void] = []
    var autoLocking = false
    var lastActivity = Date()
    var lockTimer: Timer?
    var focusTimer: Timer?
    /// Operations that hand focus to the system, such as a Touch ID prompt.
    var interactions = 0
    /// Overrides the auto-lock setting, in seconds; for tests.
    var autoLockInterval: TimeInterval?
    var focusRecheck: TimeInterval = 1.5
    /// How long an automatic lock waits for the queue before it writes a
    /// recovery copy.
    var autoLockWait: TimeInterval = 10
    var isActive: () -> Bool = { NSApp.isActive }
    var touchTicket = 0
    var touchTask: Task<Void, Never>?
    /// The last password handed to the Touch ID store; the next one waits
    /// for it, so the newest is what stays.
    var touchSave: Task<Void, Never>?
    var copyTimer: Task<Void, Never>?
    @Published var showHistory = false
    @Published var versions: [HistoryVersion] = []
    @Published var showIconPicker = false
    @Published var showGenerator = false
    /// Custom icons of this session, decoded; dropped on lock.
    @Published var iconImages: [String: NSImage] = [:]
    var iconLoads: Set<String> = []
    /// A long attachment or icon operation, shown as progress.
    @Published private(set) var working: String?
    private var operation = 0
    let preview: AttachmentPreview
    var favicons = FaviconLoader()
    var featureTask: Task<Void, Never>?
    var faviconTask: Task<Void, Never>?

    init(
        preferences: Preferences? = nil, biometrics: BiometricStore? = nil, clipboard: SecretClipboard? = nil,
        preview: AttachmentPreview? = nil
    ) {
        self.preferences = preferences ?? .shared
        self.biometrics = biometrics ?? KeychainBiometrics()
        self.clipboard = clipboard ?? SecretClipboard()
        self.preview = preview ?? AttachmentPreview()
        refreshNotice()
    }
    private(set) var openTask: Task<Void, Never>?
    private(set) var listTask: Task<Void, Never>?
    private(set) var detailTask: Task<Void, Never>?
    private(set) var revealTask: Task<Void, Never>?
    var dirty: Bool {
        guard let status else { return false }
        return status.revision > status.saved || status.problem != nil
    }
    var groupName: String {
        if !query.isEmpty { return "Search Results" }
        return groups.first { $0.id == groupID }?.name ?? "All Entries"
    }

    func chooseFile(key: Bool = false) {
        guard !opening, info == nil else { return }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.title = key ? "Choose Key File" : "Open Database"
        if !key, let type = UTType(filenameExtension: "kdbx") { panel.allowedContentTypes = [type] }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        if key {
            keyFile = url
            error = nil
        } else {
            selectFile(url)
        }
    }

    func selectFile(_ url: URL?) {
        lock()
        file = url
        keyFile = url.flatMap(preferences.keyFile(for:))
        touchIDAvailable = url != nil && biometrics.available
        touchIDEnabled = touchIDAvailable && url.map(preferences.touchID(for:)) == true
    }

    /// Offers the database opened last. A file that is not there now, on a
    /// disconnected disk for one, is left for another start.
    func selectLastFile() {
        guard file == nil, let last = preferences.lastDatabase,
            FileManager.default.fileExists(atPath: last.path)
        else { return }
        selectFile(last)
    }

    func unlock(viaTouchID: Bool = false) {
        guard info == nil, !opening, let file else { return }
        guard !password.isEmpty || keyFile != nil else {
            error = "Enter a password or choose a key file."
            return
        }
        hideSecrets()
        let reader = VaultSession()
        session = reader
        opening = true
        error = nil
        let pass = password.isEmpty ? nil : password
        let key = keyFile?.path
        let usedKey = keyFile
        openTask = Task { [weak self] in
            do {
                var (info, groups) = try await Task.detached(priority: .userInitiated) {
                    let info = try reader.openFile(path: file.path, password: pass, keyPath: key)
                    return (info, try reader.listGroups())
                }.value
                guard let self, self.session === reader, !Task.isCancelled else {
                    reader.lock()
                    return
                }
                self.password = ""
                self.keyFile = nil
                // Agreed to earlier. Writes nothing until the first change.
                if info.canConvert, self.preferences.converts(file), let ready = try? reader.enableEditing() {
                    info = ready
                }
                self.watch(reader)
                self.groups = groups
                self.info = info
                self.opening = false
                self.opened(file, password: pass, keyFile: usedKey, viaTouchID: viaTouchID)
                self.refresh()
            } catch {
                guard let self, self.session === reader, !Task.isCancelled else { return }
                reader.lock()
                self.session = nil
                self.opening = false
                self.error = Self.message(error)
                if viaTouchID {
                    self.password = ""
                    if (error as? VaultError) == .Credentials { self.forgetTouchID(file, stale: true) }
                }
            }
        }
    }

    /// Shows `text` until this operation ends; pass the result to `endWork`.
    func beginWork(_ text: String) -> Int {
        operation += 1
        working = text
        return operation
    }

    /// Ends the display of one operation, or of any if nil. An operation
    /// that a newer one replaced leaves the newer one's display alone.
    func endWork(_ id: Int? = nil) {
        if id == nil || id == operation { working = nil }
    }

    static func message(_ error: Error) -> String {
        switch error as? VaultError {
        case .Exists: return "This file already exists. Choose a new name. Nothing was overwritten."
        case .Verification: return "The saved data did not match. No copy was published."
        case .Invalid: return "Invalid name or destination. Check the selected group."
        case .ReadOnly: return "This database is read-only."
        case .Access: return "Cannot access this file. Check the path and permissions."
        case .Credentials: return "Incorrect password or key file. Check both and try again."
        case .Format: return "Unsupported file. Choose a KDBX 3.1, 4.0 or 4.1 database."
        case .Corrupt: return "The database appears damaged. Try a backup copy."
        case .Closed, .Cancelled: return "The database is locked."
        case .Unsaved: return "Some changes are not saved yet."
        case .System: return "The system could not start background saving. Close some apps and try again."
        default: return "Could not read the selected item."
        }
    }

    func selectGroup(_ id: String?) {
        guard info != nil, id != groupID || !query.isEmpty, resolveDraft() else { return }
        if id != groupID { selectionBeforeSearch = nil }
        groupID = id
        query = ""
        refresh()
    }

    func search(_ text: String) {
        guard info != nil, query != text, resolveDraft() else { return }
        if query.isEmpty { selectionBeforeSearch = entryID }
        query = text
        refresh()
    }

    /// Reorders the list in place: the selected entry, a draft and revealed
    /// values stay as they are.
    var order: EntryOrder {
        get { preferences.order }
        set {
            guard newValue != preferences.order else { return }
            objectWillChange.send()
            preferences.order = newValue
            reorder()
        }
    }
    func reorder() {
        let result = order.sorted(rows)
        if result != rows { rows = result }
    }

    private func refresh(preferred: String? = nil) {
        guard let reader = session else { return }
        listTask?.cancel()
        loadEntry(nil)
        rows = []
        loading = true
        error = nil
        let filter = query
        let group = groupID
        let order = order
        listTask = Task { [weak self] in
            do {
                if !filter.isEmpty { try await Task.sleep(nanoseconds: 150_000_000) }
                try Task.checkCancellation()
                let loaded = try await Task.detached(priority: .userInitiated) {
                    if filter.isEmpty, let group {
                        return order.sorted(try reader.listEntries(groupId: group, offset: 0, limit: .max))
                    }
                    return order.sorted(try reader.search(query: filter))
                }.value
                guard let self, self.session === reader, !Task.isCancelled else { return }
                // The order may have been changed while the list was loading.
                let result = self.order == order ? loaded : self.order.sorted(loaded)
                self.rows = result
                self.loading = false
                let restored = preferred ?? (filter.isEmpty ? self.selectionBeforeSearch : nil)
                if filter.isEmpty { self.selectionBeforeSearch = nil }
                // Only a search opens its first result by itself.
                let first = filter.isEmpty ? nil : result.first?.id
                self.loadEntry(result.first(where: { $0.id == restored })?.id ?? first)
            } catch {
                guard let self, self.session === reader, !Task.isCancelled else { return }
                self.loading = false
                self.error = Self.message(error)
            }
        }
    }

    func selectEntry(_ id: String?) {
        if id != nil && id == entryID { return }
        let context = (groupID, query)
        guard resolveDraft() else { return }
        if loading, let id {
            groupID = context.0
            query = context.1
            refresh(preferred: id)
        } else {
            loadEntry(id)
        }
    }

    private func loadEntry(_ id: String?) {
        detailTask?.cancel()
        conceal()
        detail = nil
        entryID = id
        guard let id, let reader = session else { return }
        detailTask = Task { [weak self] in
            do {
                let item = try await Task.detached(priority: .userInitiated) {
                    try reader.getEntry(entryId: id)
                }.value
                guard let self, self.session === reader, !Task.isCancelled, self.entryID == id else { return }
                self.detail = item
            } catch {
                guard let self, self.session === reader, !Task.isCancelled else { return }
                self.error = Self.message(error)
            }
        }
    }

    func toggle(_ name: String) {
        let hiding = revealed?.name == name
        conceal()
        guard !hiding, let reader = session, let id = detail?.row.id else { return }
        revealTask = Task { [weak self] in
            do {
                let value = try await Task.detached { try reader.reveal(entryId: id, name: name) }.value
                guard let self, self.session === reader, !Task.isCancelled, self.entryID == id else { return }
                self.revealed = (name, value)
            } catch {
                guard let self, self.session === reader, !Task.isCancelled else { return }
                self.error = Self.message(error)
            }
        }
    }

    func conceal() {
        hideSecrets()
        revealTask?.cancel()
        revealed = nil
    }

    func lock() {
        clipboard.clear()
        copied = nil
        copyTimer?.cancel()
        covered = false
        touchTicket += 1
        touchTask?.cancel()
        lockTimer?.invalidate()
        lockTimer = nil
        focusTimer?.invalidate()
        focusTimer = nil
        // Typed values, passwords included, stay in undo stacks otherwise.
        for window in NSApp.windows { window.undoManager?.removeAllActions() }
        dropEntryFeatures()
        draft = nil
        creating = false
        showSettings = false
        showRestore = false
        showKeyChange = false
        saving = false
        busy = nil
        statusTask?.cancel()
        status = nil
        afterSave = []
        sessionKeys = []
        newName = "Database"
        openTask?.cancel()
        listTask?.cancel()
        detailTask?.cancel()
        conceal()
        let old = session
        session = nil
        info = nil
        groups = []
        selectionBeforeSearch = nil
        groupID = nil
        rows = []
        query = ""
        entryID = nil
        detail = nil
        password = ""
        keyFile = nil
        error = nil
        opening = false
        loading = false
        old?.lock()
        refreshNotice()
    }
}

enum ConvertDecision { case convert, copy, cancel }
enum DraftDecision { case save, discard, keep }
enum ExitDecision { case saveCopy, cancel, discard }
enum ExitKind { case lock, close, quit }

extension VaultModel {
    var editable: Bool {
        (info?.readOnly == false || info?.canConvert == true) && !saving && busy == nil
            && status?.state != .reloading && !covered
    }

    /// Asks once per file before the first change to a KDBX 4.0 database.
    /// Every action that changes data calls this last, before it starts.
    func allowEditing() -> Bool {
        guard info?.canConvert == true else { return info?.readOnly == false }
        guard let session, let file else { return false }
        switch convertDecision?() ?? askConversion(file) {
        case .cancel: return false
        case .copy:
            chooseCopy()
            return false
        case .convert:
            do {
                info = try session.enableEditing()
                status = try session.saveStatus()
                preferences.setConverts(true, for: file)
                return true
            } catch {
                self.error = Self.message(error)
                return false
            }
        }
    }

    private func askConversion(_ file: URL) -> ConvertDecision {
        let name = file.lastPathComponent
        let prompt = NSAlert()
        prompt.messageText = "Convert this database to KDBX 4.1?"
        prompt.informativeText =
            "Kivarion edits KDBX 4.1 only, and “\(name)” is KDBX 4.0. Your first change saves it as 4.1. "
            + "The file as it is now is kept beside it as “\(name).bak”, the newest backup.\n\n"
            + "KeePassXC opens both versions. Some older apps cannot open 4.1.\n\n"
            + "Kivarion will not ask again for this file."
        for title in ["Convert and Edit", "Create 4.1 Copy…", "Cancel"] { prompt.addButton(withTitle: title) }
        prompt.buttons.last?.keyEquivalent = "\u{1b}"
        switch prompt.runModal() {
        case .alertFirstButtonReturn: return .convert
        case .alertSecondButtonReturn: return .copy
        default: return .cancel
        }
    }
    var currentGroup: GroupRow? { groups.first { $0.id == groupID } }
    var parentID: String? { groupID ?? groups.first?.id }

    func inside(_ id: String?, _ ancestor: String? = nil) -> Bool {
        var next = id
        while let current = next, let g = groups.first(where: { $0.id == current }) {
            if let ancestor {
                if current == ancestor { return true }
            } else if g.recycleBin && g.trashEnabled {
                return true
            }
            next = g.parentId
        }
        return false
    }

    func create(_ name: String, password: String) {
        guard info == nil, !opening else { return }
        let reader = VaultSession()
        do {
            let created = try reader.create(name: name, password: password)
            let tree = try reader.listGroups()
            lock()
            file = nil
            newName = name
            session = reader
            groups = tree
            info = created
            watch(reader)
            sessionStarted()
            refresh()
        } catch { self.error = Self.message(error) }
    }

    func beginEntry(_ item: EntryDetail? = nil) {
        guard editable, !loading, let parent = item?.row.groupId ?? parentID,
            !inside(parent), resolveDraft(), allowEditing()
        else { return }
        conceal()
        var values: [String: String] = [:]
        var masked = Set(["Password"])
        if let item {
            values["Title"] = item.row.title
            for field in item.fields {
                if let value = field.value {
                    values[field.name] = value
                } else {
                    masked.insert(field.name)
                    values[field.name] = nil
                }
            }
        }
        var start = EntryDraft(
            id: item?.row.id, parent: parent, template: item?.template, original: values, masked: masked,
            fields: values)
        start.attachments = item?.attachments ?? []
        draft = start
    }

    @discardableResult
    func resolveDraft(_ decision: DraftDecision? = nil) -> Bool {
        guard !saving, !autoLocking, busy == nil || decision == .discard else { return false }
        guard let draft else { return true }
        guard draft.changed else {
            self.draft = nil
            return true
        }
        switch decision ?? draftDecision?() ?? askDraft() {
        case .keep:
            objectWillChange.send()
            return false
        case .discard:
            self.draft = nil
            return true
        case .save:
            guard let session else { return false }
            do {
                guard draft.problem == nil else {
                    self.error = draft.problem
                    return false
                }
                let id = try session.updateEntry(id: draft.id, parent: draft.parent, changes: draft.entryChanges)
                self.draft = nil
                changed(group: draft.parent, entry: id)
                return true
            } catch {
                self.error =
                    (error as? VaultError) == .Exists
                    ? "Two fields would have the same name. Field names must differ in more than letter case."
                    : Self.message(error)
                return false
            }
        }
    }

    private func askDraft() -> DraftDecision {
        let prompt = NSAlert()
        prompt.messageText = "Save entry changes?"
        prompt.informativeText =
            status?.autosave == true
            ? "Saved changes are written to the file automatically."
            : "Save updates the database in memory. Then choose Save… in the toolbar to write it to a file."
        for title in ["Save", "Discard", "Keep Editing"] { prompt.addButton(withTitle: title) }
        prompt.buttons.last?.keyEquivalent = "\u{1b}"
        switch prompt.runModal() {
        case .alertFirstButtonReturn: return .save
        case .alertSecondButtonReturn: return .discard
        default: return .keep
        }
    }

    func changed(group: String, entry: String? = nil) {
        guard let session else { return }
        status = try? session.saveStatus()
        do { groups = try session.listGroups() } catch {
            self.error = Self.message(error)
            return
        }
        groupID = group
        query = ""
        selectionBeforeSearch = nil
        refresh(preferred: entry)
    }

    func saveGroup(_ id: String?, parent: String, name: String) {
        guard editable, let session, resolveDraft(), allowEditing() else { return }
        if let id, groups.first(where: { $0.id == id })?.name == name { return }
        do {
            let selected = try session.saveGroup(id: id, parent: parent, name: name)
            changed(group: selected)
        } catch { self.error = Self.message(error) }
    }

    func relocate(_ id: String, group: Bool, action: VaultAction) {
        guard editable, let session, resolveDraft(), allowEditing() else { return }
        if action == .permanent || action == .trash {
            let prompt = NSAlert()
            let permanent = action == .permanent
            prompt.messageText =
                permanent ? "Permanently delete this item?" : "Move this item to the Recycle Bin?"
            prompt.informativeText =
                permanent
                ? "All nested items and history will be deleted from this session. This cannot be undone."
                : "You can restore this item later."
            prompt.addButton(withTitle: "Cancel")
            prompt.addButton(withTitle: permanent ? "Delete Permanently" : "Move to Recycle Bin")
                .hasDestructiveAction = true
            guard prompt.runModal() == .alertSecondButtonReturn else { return }
        }
        do {
            let target = try session.relocate(id: id, isGroup: group, action: action)
            changed(
                group: group && action != .permanent ? id : target,
                entry: group || action == .permanent ? nil : id)
        } catch { self.error = Self.message(error) }
    }

    func chooseCopy(after: (() -> Void)? = nil) {
        guard info?.canCopy == true, resolveDraft() else { return }
        let panel = NSSavePanel()
        panel.title = file == nil ? "Save Database" : "Save a new KDBX 4.1 copy"
        panel.message =
            file == nil
            ? "Choose an unused file name. Later changes are saved to this file automatically."
            : "Choose an unused file name. The original stays unchanged. Older clients may not open KDBX 4.1."
        panel.nameFieldStringValue =
            file.map { $0.deletingPathExtension().lastPathComponent + " copy.kdbx" } ?? (newName + ".kdbx")
        panel.directoryURL = file?.deletingLastPathComponent()
        if let type = UTType(filenameExtension: "kdbx") { panel.allowedContentTypes = [type] }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        // A new database has no original to tell the copy from.
        if file == nil { return saveCopy(url, after: after) }
        let prompt = NSAlert()
        prompt.messageText = "Create and open a KDBX 4.1 copy?"
        prompt.informativeText =
            url.path
            + "\n\nThe original remains unchanged. This copy uses the same credentials and requires a client that supports KDBX 4.1."
        prompt.addButton(withTitle: "Create Copy")
        prompt.addButton(withTitle: "Cancel")
        guard prompt.runModal() == .alertFirstButtonReturn else { return }
        saveCopy(url, after: after)
    }

    func saveCopy(_ url: URL, after: (() -> Void)? = nil) {
        guard url.isFileURL, busy == nil, let source = session, info?.canCopy == true, resolveDraft() else {
            return
        }
        saving = true
        error = nil
        let next = VaultSession()
        let selected = entryID
        copyTask = Task { [weak self] in
            do {
                let (newInfo, tree) = try await Task.detached(priority: .userInitiated) {
                    let newInfo = try next.copyFrom(source: source, path: url.path)
                    return (newInfo, try next.listGroups())
                }.value
                guard let self, self.session === source else {
                    next.lock()
                    return
                }
                self.session = next
                // Results still on the way from the old session are dropped.
                self.iconLoads = Set(self.iconImages.keys)
                self.info = newInfo
                self.groups = tree
                self.file = url
                self.preferences.lastDatabase = url
                self.saving = false
                self.afterSave = []
                self.watch(next)
                self.refresh(preferred: selected)
                source.lock()
                after?()
            } catch {
                guard let self, self.session === source else { return }
                self.saving = false
                self.error = Self.message(error)
                if self.exiting != nil { self.finishExit(false) }
            }
        }
    }

    func settings() {
        if resolveDraft() { showSettings = true }
    }
}
