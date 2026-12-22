import AppKit
import CryptoKit
import SwiftUI
import XCTest

@testable import KivarionNative

/// Serves icon.horse requests from memory and counts them.
final class IconServer: URLProtocol {
    nonisolated(unsafe) static var responses: [String: (Int, Data)] = [:]
    nonisolated(unsafe) static var requests: [URL] = []
    nonisolated(unsafe) static var delay: UInt32 = 0
    static let lock = NSLock()

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        guard let url = request.url else { return }
        Self.lock.lock()
        Self.requests.append(url)
        let (status, body) = Self.responses[url.lastPathComponent] ?? (404, Data())
        Self.lock.unlock()
        if Self.delay > 0 { usleep(Self.delay) }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: [:])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@MainActor
final class EntryFeatureTests: XCTestCase {
    static let png = Data(
        base64Encoded:
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")!
    var folder: URL!
    var preferences: Preferences!
    var pasteboard: NSPasteboard!
    var shown: [URL] = []

    override func setUp() async throws {
        _ = NSApplication.shared
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        preferences = Preferences(
            defaults: try XCTUnwrap(UserDefaults(suiteName: "kivarion.tests." + UUID().uuidString)),
            recoveryFolder: folder.appendingPathComponent("Recovery"))
        pasteboard = NSPasteboard(name: NSPasteboard.Name("kivarion.tests." + UUID().uuidString))
        shown = []
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
        pasteboard.releaseGlobally()
    }

    private func makeModel() -> VaultModel {
        let preview = AttachmentPreview(root: folder.appendingPathComponent("previews"))
        preview.present = { [weak self] in self?.shown.append($0) }
        let model = VaultModel(
            preferences: preferences, biometrics: FakeBiometrics(), clipboard: SecretClipboard(pasteboard: pasteboard),
            preview: preview)
        model.isActive = { true }
        model.draftDecision = { XCTFail("no draft question expected"); return .keep }
        model.exitDecision = { XCTFail("no exit question expected"); return .cancel }
        return model
    }

    private func settle(_ model: VaultModel) async {
        await model.featureTask?.value
        await model.faviconTask?.value
        await model.copyTask?.value
        await model.listTask?.value
        await model.detailTask?.value
    }

    func testAttachmentsInTheEditor() async throws {
        let model = VaultModel()
        _ = try await makeVault(model)
        func names() -> [String]? { model.detail?.attachments.map(\.name) }

        // A new entry can have a file before it is saved.
        model.beginEntry()
        model.draft?.fields["Title"] = "Files"
        let note = try file("note.txt", Data("first".utf8))
        model.attachToDraft(from: note)
        // Saving does not leave behind a file that is still being read.
        XCTAssertFalse(model.resolveDraft(.save))
        XCTAssertNotNil(model.draft)
        await model.featureTask?.value
        XCTAssertEqual(model.draft?.attached.map { $0.name() }, ["note.txt"])
        // What was chosen is saved, whatever happens to the file later.
        try FileManager.default.removeItem(at: note)
        XCTAssertTrue(model.resolveDraft(.save))
        await settle(model)
        XCTAssertEqual(names(), ["note.txt"])

        // Closing without saving changes nothing.
        let id = try XCTUnwrap(model.detail?.row.id)
        model.beginEntry(model.detail)
        XCTAssertEqual(model.draft?.changed, false)
        model.draft?.detached.insert("note.txt")
        model.attachToDraft(from: try file("other.txt", Data("other".utf8)))
        await model.featureTask?.value
        XCTAssertEqual(model.draft?.changed, true)
        if let folder = ProcessInfo.processInfo.environment["NATIVE_TEST_SECRETS"] {
            try await snapshot(model, to: URL(fileURLWithPath: folder + "/editor-files.png"))
        }
        XCTAssertTrue(model.resolveDraft(.discard))
        XCTAssertEqual(try model.session?.getEntry(entryId: id).attachments.map(\.name), ["note.txt"])

        // One Save changes a field, deletes a file and adds two.
        model.beginEntry(model.detail)
        model.draft?.fields["Title"] = "Edited"
        model.attachToDraft(from: try file("NOTE.txt", Data("second".utf8)))
        await model.featureTask?.value
        XCTAssertEqual(model.draft?.attached.map { $0.name() }, ["NOTE (2).txt"])
        model.draft?.detached.insert("note.txt")
        model.attachToDraft(from: try file("other.txt", Data("other".utf8)))
        await model.featureTask?.value
        XCTAssertTrue(model.resolveDraft(.save))
        await settle(model)
        XCTAssertEqual(names(), ["NOTE (2).txt", "other.txt"])
        XCTAssertEqual(model.detail?.row.title, "Edited")
        XCTAssertEqual(model.detail?.historyCount, 1)

        // A file read for a draft that is gone does not reach the next one.
        model.beginEntry(model.detail)
        model.attachToDraft(from: try file("late.txt", Data("late".utf8)))
        XCTAssertTrue(model.resolveDraft(.discard))
        model.beginEntry(model.detail)
        await model.featureTask?.value
        XCTAssertEqual(model.draft?.attached.count, 0)
        XCTAssertEqual(model.draft?.reading, 0)
        XCTAssertTrue(model.resolveDraft(.discard))
        model.lock()
    }

    func testIconsLoadAfterAnotherOpening() async throws {
        let model = VaultModel()
        let url = try await makeVault(model)
        model.beginEntry()
        model.draft?.fields["Title"] = "Icon"
        model.resolveDraft(.save)
        await settle(model)
        model.setIconImage(from: try file("icon.png", Self.png))
        await settle(model)
        let icon = try XCTUnwrap(model.rows.compactMap(\.customIcon).first)
        try await until("icon saved") { model.status?.state == .saved }
        model.lock()

        // A view of the locked session asks while the file is still opening.
        model.selectFile(url)
        model.password = "123"
        model.unlock()
        XCTAssertTrue(model.opening)
        XCTAssertNil(model.iconImage(icon))
        await model.openTask?.value
        await settle(model)
        XCTAssertNotNil(model.info)
        try await until("icon loaded") { model.iconImage(icon) != nil }
        // The missing icon sign is a template symbol.
        XCTAssertEqual(model.iconImage(icon)?.isTemplate, false)
        model.lock()
    }

    private func makeVault(_ model: VaultModel) async throws -> URL {
        let url = folder.appendingPathComponent("features.kdbx")
        model.create("Features", password: "123")
        model.saveCopy(url)
        await settle(model)
        XCTAssertEqual(model.status?.autosave, true)
        return url
    }

    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<400 {
            if done() { return }
            try await Task.sleep(nanoseconds: 25_000_000)
        }
        XCTFail("Timed out waiting for \(what)")
        throw CancellationError()
    }

    private func snapshot(_ model: VaultModel, to file: URL) async throws {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1140, height: 730), styleMask: [.titled, .resizable],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let host = NSHostingView(rootView: NativeRoot(model: model))
        let content = try XCTUnwrap(window.contentView)
        host.frame = content.bounds
        content.addSubview(host)
        window.orderBack(nil)
        try await Task.sleep(nanoseconds: 500_000_000)
        host.layoutSubtreeIfNeeded()
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try bitmap.representation(using: .png, properties: [:])?.write(to: file)
    }

    private func sha(_ data: Data) -> String { SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() }

    private func file(_ name: String, _ data: Data) throws -> URL {
        let url = folder.appendingPathComponent(name)
        try data.write(to: url)
        return url
    }

    private func reveal(_ model: VaultModel, _ name: String) throws -> String {
        try XCTUnwrap(model.session).reveal(entryId: try XCTUnwrap(model.entryID), name: name)
    }

    /// The scenario of the plan: a card with a custom field, a custom icon
    /// and attachments is created, changed, saved, reopened and restored.
    func testCardHistoryIconAndAttachmentsThroughTheFile() async throws {
        let model = makeModel()
        let url = try await makeVault(model)

        model.beginCard()
        var draft = try XCTUnwrap(model.draft)
        XCTAssertTrue(draft.isCard)
        draft.fields["Cardholder"] = "TEST HOLDER"
        draft.fields["Card Number"] = CreditCard.numberInput("0004-1111-1111-1111 9999")
        XCTAssertEqual(draft.fields["Card Number"], "0004 1111 1111 1111 999")
        draft.fields["Card Number"] = "0004 1111 1111 1111"
        draft.fields["Expiry Date"] = "13/29"
        XCTAssertNotNil(draft.problem)
        draft.fields["Expiry Date"] = CreditCard.normalizeExpiry("8/2029")
        XCTAssertNil(draft.problem)
        draft.fields["CVV/CVC"] = "012"
        draft.fields["PIN"] = "0042"
        XCTAssertTrue(draft.addField("Code word", protected: true))
        draft.fields["Code word"] = "hidden"
        model.draft = draft
        XCTAssertTrue(model.resolveDraft(.save), model.error ?? "")
        await settle(model)
        var item = try XCTUnwrap(model.detail)
        XCTAssertEqual(item.template, CreditCard.template)
        XCTAssertEqual(item.row.icon, 66)
        XCTAssertEqual(
            Set(item.fields.filter { $0.value == nil }.map(\.name)), ["Card Number", "CVV/CVC", "PIN", "Code word"])
        XCTAssertEqual(item.fields.first { $0.name == "Expiry Date" }?.value, "08/29")
        model.copyField("Card Number")
        try await until("card number copied") { pasteboard.string(forType: .string) == "0004111111111111" }

        // Attachments: one ordinary, one past 10 MB that is refused, then taken.
        let scan = Data((0..<70_000).map { UInt8($0 % 251) })
        model.addAttachment(from: try file("scan.bin", scan))
        await settle(model)
        let big = folder.appendingPathComponent("big.bin")
        XCTAssertTrue(FileManager.default.createFile(atPath: big.path, contents: nil))
        let handle = try FileHandle(forWritingTo: big)
        try handle.truncate(atOffset: UInt64(VaultModel.largeAttachment) + 1)
        try handle.close()
        var asked: [String] = []
        model.confirm = { title, _ in asked.append(title); return false }
        model.addAttachment(from: big)
        await settle(model)
        XCTAssertEqual(asked, ["Attach a large file?"])
        XCTAssertEqual(model.detail?.attachments.map(\.name), ["scan.bin"])
        model.confirm = { _, _ in true }
        model.addAttachment(from: big)
        await settle(model)
        XCTAssertEqual(model.detail?.attachments.count, 2)
        model.removeAttachment("big.bin")
        await settle(model)
        model.addAttachment(from: try file("SCAN.BIN", Data("second".utf8)))
        await settle(model)
        XCTAssertEqual(model.detail?.attachments.map(\.name), ["SCAN (2).BIN", "scan.bin"])
        model.renameAttachment("SCAN (2).BIN", to: "Scan.bin")
        XCTAssertEqual(model.error, "Another attachment of this entry is already named Scan.bin.")
        model.error = nil
        model.renameAttachment("SCAN (2).BIN", to: "notes.txt")
        await settle(model)
        XCTAssertEqual(model.detail?.attachments.map(\.name), ["notes.txt", "scan.bin"])

        // Quick Look gets a private file, removed when it closes.
        model.previewAttachment("scan.bin")
        await settle(model)
        let previewed = try XCTUnwrap(shown.last)
        XCTAssertEqual(try Data(contentsOf: previewed), scan)
        let mode = try FileManager.default.attributesOfItem(atPath: previewed.path)[.posixPermissions] as? Int
        XCTAssertEqual(mode, 0o600)
        model.preview.close()
        XCTAssertFalse(FileManager.default.fileExists(atPath: previewed.deletingLastPathComponent().path))

        // A custom icon; an image over 256 KB is refused before reading.
        model.setIconImage(from: try file("icon.png", Self.png))
        await settle(model)
        let icon = try XCTUnwrap(model.detail?.row.customIcon)
        try await until("icon decoded") { model.iconImage(icon) != nil }
        model.setIconImage(from: try file("huge.png", Self.png + Data(count: 300 * 1024)))
        XCTAssertTrue(model.error?.contains("under 256 KB") == true)
        model.error = nil
        XCTAssertEqual(model.detail?.row.customIcon, icon)

        // Change the card, then restore the version before the change.
        item = try XCTUnwrap(model.detail)
        model.beginEntry(item)
        model.draft?.fields["PIN"] = "9999"
        model.draft?.fields["Title"] = "Changed card"
        XCTAssertTrue(model.resolveDraft(.save))
        await settle(model)
        XCTAssertEqual(try reveal(model, "PIN"), "9999")
        model.openHistory()
        await settle(model)
        XCTAssertTrue(model.showHistory)
        let previous = try XCTUnwrap(model.versions.first)
        let described = previous.changes.map { "\($0.name)=\($0.before ?? "-")>\($0.after ?? "-")" }
        XCTAssertEqual(described, ["Title=New credit card>Changed card", "PIN=>"])
        XCTAssertTrue(previous.changes.allSatisfy { !($0.before ?? "").contains("0042") })
        model.restoreVersion(previous)
        await settle(model)
        XCTAssertFalse(model.showHistory)
        XCTAssertEqual(try reveal(model, "PIN"), "0042")
        XCTAssertEqual(model.detail?.row.title, "New credit card")

        // Written by the queue; reopened from the file.
        let flushed = await model.flushed()
        XCTAssertEqual(flushed?.state, .saved)
        let entry = try XCTUnwrap(model.entryID)
        model.lock()
        model.selectFile(url)
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        await settle(model)
        model.selectEntry(entry)
        await settle(model)
        item = try XCTUnwrap(model.detail)
        XCTAssertEqual(item.template, CreditCard.template)
        XCTAssertEqual(item.row.customIcon, icon)
        XCTAssertEqual(item.attachments.map(\.name), ["notes.txt", "scan.bin"])
        for (name, value) in [("Card Number", "0004 1111 1111 1111"), ("CVV/CVC", "012"), ("PIN", "0042"), ("Code word", "hidden")] {
            XCTAssertEqual(try reveal(model, name), value)
            XCTAssertNil(item.fields.first { $0.name == name }?.value, name)
        }
        let exported = folder.appendingPathComponent("exported.bin")
        model.exportAttachment("scan.bin", to: exported)
        await settle(model)
        XCTAssertEqual(sha(try Data(contentsOf: exported)), sha(scan))
        // Never over the open database, a backup or a key file.
        let key = try file("vault.key", Data("key".utf8))
        preferences.setKeyFile(key, for: folder.appendingPathComponent("another.kdbx"))
        let newKey = try file("new.key", Data("new key".utf8))
        model.sessionKeys = [newKey.path]
        for target in [url, URL(fileURLWithPath: url.path + ".bak"), key, newKey] {
            let before = try Data(contentsOf: target)
            model.error = nil
            model.exportAttachment("scan.bin", to: target)
            await settle(model)
            XCTAssertTrue(model.error?.contains("Nothing was replaced") == true, target.lastPathComponent)
            XCTAssertEqual(try Data(contentsOf: target), before)
        }
        model.error = nil
        XCTAssertGreaterThanOrEqual(item.historyCount, 7)
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_SNAPSHOT7"] {
            _ = model.iconImage(icon)
            try await until("icon decoded") { model.iconImages[icon] != nil }
            try await snapshot(model, to: URL(fileURLWithPath: path))
        }

        // A preview that finishes after a lock is removed, not shown.
        let before = shown.count
        model.previewAttachment("scan.bin")
        let late = model.featureTask
        model.lock()
        await late?.value
        XCTAssertEqual(shown.count, before)
        let left = (try? FileManager.default.contentsOfDirectory(atPath: model.preview.root.path)) ?? []
        XCTAssertTrue(left.isEmpty, "\(left)")

        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_FEATURES"] {
            try? FileManager.default.removeItem(atPath: path)
            try FileManager.default.copyItem(at: url, to: URL(fileURLWithPath: path))
            try scan.write(to: URL(fileURLWithPath: path + ".scan"))
        }
    }

    func testDraftTracksCustomFieldsRenamesAndProtection() {
        var draft = EntryDraft(
            id: "entry", parent: "group", original: ["Title": "T", "Visible": "v"], masked: ["Password", "Secret"],
            fields: ["Title": "T", "Visible": "v"])
        XCTAssertFalse(draft.changed)
        XCTAssertEqual(draft.customNames, ["Secret", "Visible"])
        XCTAssertNotNil(draft.nameProblem("title"))
        XCTAssertNotNil(draft.nameProblem("SECRET"))
        XCTAssertNotNil(draft.nameProblem(" x"))
        XCTAssertFalse(draft.addField("Visible", protected: false))
        // A protected value Swift never saw is renamed in Rust.
        XCTAssertTrue(draft.renameField("Secret", to: "Token"))
        XCTAssertTrue(draft.renameField("Token", to: "Key"))
        XCTAssertEqual(draft.entryChanges.renamed, ["Secret": "Key"])
        XCTAssertTrue(draft.protection.isEmpty)
        XCTAssertTrue(draft.renameField("Key", to: "Secret"))
        XCTAssertTrue(draft.entryChanges.renamed.isEmpty)
        XCTAssertFalse(draft.changed)
        draft.protected.insert("Visible")
        XCTAssertEqual(draft.protection, ["Visible": true])
        XCTAssertTrue(draft.addField("New", protected: true))
        XCTAssertEqual(draft.entryChanges.fields, ["New": ""])
        XCTAssertEqual(draft.protection, ["Visible": true, "New": true])
        draft.removeField("New")
        XCTAssertEqual(draft.entryChanges.fields, [:])
        XCTAssertTrue(draft.renameField("Visible", to: "Shown"))
        draft.removeField("Shown")
        XCTAssertEqual(draft.entryChanges.removed, ["Visible"])
        XCTAssertTrue(draft.entryChanges.renamed.isEmpty)
        draft.removeField("Title")
        XCTAssertEqual(draft.fields["Title"], "T")
        XCTAssertNil(draft.entryChanges.template)
    }

    func testCustomFieldsThroughTheModel() async throws {
        let model = makeModel()
        _ = try await makeVault(model)
        model.beginEntry()
        model.draft?.fields = ["Title": "Fields", "Password": "pw"]
        XCTAssertTrue(model.draft?.addField("E-mail", protected: false) == true)
        model.draft?.fields["E-mail"] = "test@example.com"
        XCTAssertTrue(model.draft?.addField("Recovery", protected: true) == true)
        model.draft?.fields["Recovery"] = "r3c"
        XCTAssertTrue(model.resolveDraft(.save), model.error ?? "")
        await settle(model)
        var item = try XCTUnwrap(model.detail)
        XCTAssertNil(item.template)
        XCTAssertEqual(item.fields.map(\.name), ["E-mail", "Password", "Recovery"])
        XCTAssertEqual(item.fields.first?.value, "test@example.com")
        XCTAssertNil(item.fields.last?.value)
        // Rename and unprotect without ever loading the value.
        model.beginEntry(item)
        XCTAssertTrue(model.draft?.renameField("Recovery", to: "Backup code") == true)
        model.draft?.protected.remove("Backup code")
        XCTAssertTrue(model.resolveDraft(.save), model.error ?? "")
        await settle(model)
        item = try XCTUnwrap(model.detail)
        XCTAssertEqual(item.fields.first { $0.name == "Backup code" }?.value, "r3c")
        model.copyField("Title")
        XCTAssertEqual(pasteboard.string(forType: .string), "Fields")
        XCTAssertNil(pasteboard.data(forType: SecretClipboard.concealed))
    }

    func testCardRulesLinksAndIcons() throws {
        XCTAssertEqual(CreditCard.formatNumber("0004111111111111"), "0004 1111 1111 1111")
        XCTAssertEqual(CreditCard.formatNumber("12ab"), "12ab")
        XCTAssertEqual(CreditCard.numberForCopy("0004 1111-1111 1111"), "0004111111111111")
        XCTAssertTrue(CreditCard.passesLuhn("4111111111111111"))
        XCTAssertFalse(CreditCard.passesLuhn("4111111111111112"))
        XCTAssertEqual(CreditCard.normalizeExpiry("8/29"), "08/29")
        XCTAssertEqual(CreditCard.normalizeExpiry("08-2031"), "08/31")
        XCTAssertEqual(CreditCard.normalizeExpiry("0829"), "08/29")
        XCTAssertNil(CreditCard.normalizeExpiry("13/29"))
        XCTAssertNil(CreditCard.normalizeExpiry("08/1999"))
        let june2027 = try XCTUnwrap(DateComponents(calendar: .init(identifier: .gregorian), year: 2027, month: 6, day: 15).date)
        XCTAssertTrue(CreditCard.isExpired("05/27", now: june2027))
        XCTAssertFalse(CreditCard.isExpired("06/27", now: june2027))
        XCTAssertEqual(CreditCard.warning("Expiry Date", "05/27", now: june2027), "This card has expired.")
        XCTAssertTrue(CreditCard.warning("Card Number", "1234")?.contains("too short") == true)
        XCTAssertTrue(CreditCard.warning("Card Number", "4111 1111 1111 1112")?.contains("Luhn") == true)
        XCTAssertNil(CreditCard.warning("Card Number", "4111 1111 1111 1111"))
        XCTAssertNotNil(CreditCard.error("Expiry Date", "8/29"))
        XCTAssertNil(CreditCard.error("Expiry Date", ""))

        XCTAssertEqual(verifiedLink("example.com/login")?.absoluteString, "https://example.com/login")
        XCTAssertEqual(verifiedLink("http://example.com")?.scheme, "http")
        for bad in ["javascript:alert(1)", "file:///etc/passwd", "https://user:pw@example.com", "ftp://x", "", "a b"] {
            XCTAssertNil(verifiedLink(bad), bad)
        }
        XCTAssertTrue(isEmailField(" E-Mail ") && isEmailField("mail") && !isEmailField("mailbox"))

        XCTAssertEqual(StandardIcons.all.count, 69)
        for (id, icon) in StandardIcons.all.enumerated() {
            XCTAssertNotNil(NSImage(systemSymbolName: icon.symbol, accessibilityDescription: nil), "\(id) \(icon.symbol)")
        }
        XCTAssertEqual(StandardIcons.symbol(500), "key")
    }

    func testGeneratorAppliesOnlyWhenAsked() async throws {
        let options = PasswordOptions(length: 24, upper: false, lower: true, digits: true, symbols: false, excludeSimilar: true)
        let password = try generatePassword(options: options)
        XCTAssertEqual(password.count, 24)
        XCTAssertTrue(password.allSatisfy { "abcdefghijkmnopqrstuvwxyz23456789".contains($0) })
        XCTAssertThrowsError(
            try generatePassword(
                options: PasswordOptions(length: 8, upper: false, lower: false, digits: false, symbols: false, excludeSimilar: false)))
        XCTAssertEqual(passwordStrength(bits: optionsEntropy(options: options)), "Excellent")
        XCTAssertEqual(passwordStrength(bits: passwordEntropy(password: "123")), "Weak")
        preferences.generator = options
        XCTAssertEqual(preferences.generator, options)

        let model = makeModel()
        _ = try await makeVault(model)
        model.beginEntry()
        model.draft?.fields["Title"] = "Generated"
        model.showGenerator = true
        XCTAssertNil(model.draft?.fields["Password"])
        model.applyGenerated(password)
        XCTAssertFalse(model.showGenerator)
        XCTAssertEqual(model.draft?.fields["Password"], password)
        XCTAssertTrue(model.resolveDraft(.save))
        await settle(model)
        XCTAssertEqual(try reveal(model, "Password"), password)
    }

    func testSiteIconsAreOptInLimitedAndCancelledByLock() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [IconServer.self]
        IconServer.responses = [
            "example.com": (200, Self.png), "huge.example": (200, Data(repeating: 0x89, count: 300 * 1024)),
            "slow.example": (200, Self.png),
        ]
        IconServer.requests = []
        let model = makeModel()
        model.favicons = FaviconLoader(session: URLSession(configuration: configuration))
        _ = try await makeVault(model)
        func entry(_ url: String) async throws {
            model.beginEntry()
            model.draft?.fields = ["Title": url, "URL": url]
            XCTAssertTrue(model.resolveDraft(.save))
            await settle(model)
        }
        try await entry("https://example.com/login")
        XCTAssertFalse(model.canDownloadIcon)
        model.downloadSiteIcon()
        await settle(model)
        XCTAssertTrue(IconServer.requests.isEmpty, "nothing is sent while the setting is off")

        preferences.downloadSiteIcons = true
        XCTAssertTrue(model.canDownloadIcon)
        model.downloadSiteIcon()
        await settle(model)
        XCTAssertEqual(IconServer.requests.map(\.absoluteString), ["https://icon.horse/icon/example.com"])
        XCTAssertNotNil(model.detail?.row.customIcon, model.error ?? "")

        try await entry("https://huge.example")
        model.downloadSiteIcon()
        await settle(model)
        XCTAssertEqual(model.error, "Could not download an icon for this site.")
        XCTAssertNil(model.detail?.row.customIcon)
        model.error = nil

        try await entry("https://slow.example")
        IconServer.delay = 300_000
        defer { IconServer.delay = 0 }
        model.downloadSiteIcon()
        let pending = model.faviconTask
        model.lock()
        await pending?.value
        XCTAssertNil(model.error)
        XCTAssertNil(model.info)
    }

    func testALateIconAnswerEndsOnlyItsOwnWorkAndChangesNothingElse() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [IconServer.self]
        IconServer.responses = ["slow.example": (200, Self.png)]
        IconServer.delay = 200_000
        defer { IconServer.delay = 0 }
        let model = makeModel()
        model.favicons = FaviconLoader(session: URLSession(configuration: configuration))
        _ = try await makeVault(model)
        preferences.downloadSiteIcons = true
        var ids: [String] = []
        for title in ["First", "Second"] {
            model.beginEntry()
            model.draft?.fields = ["Title": title, "URL": "https://slow.example"]
            XCTAssertTrue(model.resolveDraft(.save))
            await settle(model)
            ids.append(try XCTUnwrap(model.entryID))
        }
        func icons() throws -> [String?] {
            try ids.map { try XCTUnwrap(model.session).getEntry(entryId: $0).row.customIcon }
        }

        // Nothing selected, then another entry selected, when it arrives;
        // the same for a failure.
        for (next, status) in [(nil, 200), (ids[0], 200), (ids[0], 404)] {
            IconServer.responses["slow.example"] = (status, Self.png)
            model.selectEntry(ids[1])
            await settle(model)
            model.downloadSiteIcon()
            XCTAssertNotNil(model.working)
            model.selectEntry(next)
            await settle(model)
            XCTAssertNil(model.working)
            XCTAssertNil(model.error)
            XCTAssertEqual(try icons(), [nil, nil])
        }
        IconServer.responses["slow.example"] = (200, Self.png)

        // Turned off while it was under way.
        model.selectEntry(ids[1])
        await settle(model)
        model.downloadSiteIcon()
        preferences.downloadSiteIcons = false
        await settle(model)
        XCTAssertNil(model.working)
        XCTAssertEqual(try icons(), [nil, nil])
        preferences.downloadSiteIcons = true

        // A newer operation keeps its display until it ends itself.
        model.downloadSiteIcon()
        let newer = model.beginWork("Newer")
        await settle(model)
        XCTAssertEqual(model.working, "Newer")
        XCTAssertNotNil(try icons()[1])
        model.endWork(newer)
        XCTAssertNil(model.working)

        // The first download is cancelled by the second.
        model.selectEntry(ids[0])
        await settle(model)
        model.downloadSiteIcon()
        let first = model.faviconTask
        model.downloadSiteIcon()
        await first?.value
        XCTAssertNotNil(model.working)
        await settle(model)
        XCTAssertNil(model.working)
        XCTAssertNotNil(try icons()[0])
        model.lock()
    }

    func testStalePreviewsAreRemovedAtLaunch() throws {
        let root = folder.appendingPathComponent("previews")
        let stale = root.appendingPathComponent("preview-999999-1")
        let live = root.appendingPathComponent("preview-1-1")
        for dir in [stale, live] {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try Data("decrypted".utf8).write(to: dir.appendingPathComponent("a.txt"))
        }
        AttachmentPreview(root: root).clearStale()
        XCTAssertFalse(FileManager.default.fileExists(atPath: stale.path))
        // Process 1 (launchd) runs: its directory is another app's preview.
        XCTAssertTrue(FileManager.default.fileExists(atPath: live.appendingPathComponent("a.txt").path))
    }
}
