import AppKit
import SQLite3
import Security
import SwiftUI
import XCTest

@testable import KivarionNative

/// Touch ID without a finger: secrets in memory, an optional pause that
/// stands for the system prompt, and scripted failures.
final class FakeBiometrics: BiometricStore, @unchecked Sendable {
    private let lock = NSLock()
    private var stored: [String: String] = [:]
    private var count = 0
    var available = true
    let storage = "test store"
    var prompt: UInt64 = 0
    var loadError: BiometricError?
    var saveError: BiometricError?

    private func locked<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }
    var secrets: [String: String] {
        get { locked { stored } }
        set { locked { stored = newValue } }
    }
    var saves: Int { locked { count } }

    func save(_ secret: String, account: String) async throws {
        if let saveError { throw saveError }
        locked {
            stored[account] = secret
            count += 1
        }
    }
    func load(account: String) async throws -> String {
        if prompt > 0 { try? await Task.sleep(nanoseconds: prompt) }
        if let loadError { throw loadError }
        guard let secret = locked({ stored[account] }) else { throw BiometricError.missing }
        return secret
    }
    func delete(account: String) { locked { stored[account] = nil } }
    func deleteAll() -> Bool { locked { stored = [:] }; return true }
}

@MainActor
final class ProtectionTests: XCTestCase {
    private var folder: URL!
    private var recovery: URL!
    private var preferences: Preferences!
    private var pasteboard: NSPasteboard!
    private var biometrics: FakeBiometrics!

    override func setUp() async throws {
        _ = NSApplication.shared
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        let suite = "kivarion.tests." + UUID().uuidString
        recovery = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + "-Recovery")
        preferences = Preferences(
            defaults: try XCTUnwrap(UserDefaults(suiteName: suite)), recoveryFolder: recovery)
        pasteboard = NSPasteboard(name: NSPasteboard.Name("kivarion.tests." + UUID().uuidString))
        biometrics = FakeBiometrics()
    }

    override func tearDown() async throws {
        try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path)
        try? FileManager.default.removeItem(at: folder)
        try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: recovery.path)
        try? FileManager.default.removeItem(at: recovery)
        pasteboard.releaseGlobally()
    }

    private func makeModel() -> VaultModel {
        let model = VaultModel(
            preferences: preferences, biometrics: biometrics, clipboard: SecretClipboard(pasteboard: pasteboard))
        model.isActive = { true }
        model.draftDecision = { XCTFail("no draft question expected"); return .keep }
        model.exitDecision = { XCTFail("no exit question expected"); return .cancel }
        return model
    }

    private func fixture(_ name: String) -> URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../fixtures/\(name).kdbx").standardizedFileURL
    }

    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<400 {
            if done() { return }
            try await Task.sleep(nanoseconds: 25_000_000)
        }
        XCTFail("Timed out waiting for \(what)")
        throw CancellationError()
    }

    private func unlock(_ model: VaultModel, _ url: URL, _ password: String = "123") async throws {
        model.selectFile(url)
        model.password = password
        model.unlock()
        await model.openTask?.value
        XCTAssertNotNil(model.info, model.error ?? "")
        await model.listTask?.value
        await model.detailTask?.value
    }

    /// A KDBX 4.1 file with autosave, written as a copy of a new database.
    private func makeVault(_ model: VaultModel, _ name: String = "vault.kdbx") async throws -> URL {
        let url = folder.appendingPathComponent(name)
        model.create("Protected", password: "123")
        model.saveCopy(url)
        await model.copyTask?.value
        await model.listTask?.value
        await model.detailTask?.value
        XCTAssertEqual(model.status?.autosave, true)
        return url
    }

    private func addGroup(_ model: VaultModel, _ name: String) throws {
        let root = try XCTUnwrap(model.groups.first?.id)
        model.saveGroup(nil, parent: root, name: name)
        XCTAssertNil(model.error)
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
        try await Task.sleep(nanoseconds: 300_000_000)
        host.layoutSubtreeIfNeeded()
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try bitmap.representation(using: .png, properties: [:])?.write(to: file)
    }

    private func groupNames(_ url: URL, _ password: String = "123") throws -> [String] {
        let reader = VaultSession()
        defer { reader.lock() }
        _ = try reader.openFile(path: url.path, password: password, keyPath: nil)
        return try reader.listGroups().map(\.name)
    }

    func testClipboardRemovesOnlyItsOwnSecrets() async throws {
        let clipboard = SecretClipboard(pasteboard: pasteboard)
        clipboard.copy("s3cret", secret: true, clearAfter: 1)
        XCTAssertNotNil(pasteboard.data(forType: SecretClipboard.concealed))
        XCTAssertTrue(clipboard.holdsSecret)
        // Another app copies before the timer: its text stays.
        pasteboard.clearContents()
        pasteboard.setString("theirs", forType: .string)
        XCTAssertFalse(clipboard.holdsSecret)
        try await Task.sleep(nanoseconds: 1_300_000_000)
        XCTAssertEqual(pasteboard.string(forType: .string), "theirs")
        clipboard.clear()
        XCTAssertEqual(pasteboard.string(forType: .string), "theirs")

        clipboard.copy("s3cret", secret: true, clearAfter: 1)
        try await Task.sleep(nanoseconds: 1_300_000_000)
        XCTAssertNil(pasteboard.string(forType: .string))

        clipboard.copy("user", secret: false, clearAfter: 1)
        XCTAssertNil(pasteboard.data(forType: SecretClipboard.concealed))
        clipboard.clear()
        XCTAssertEqual(pasteboard.string(forType: .string), "user")

        // Through the window: a password copy is removed by the lock, and a
        // copy is never taken from a closed session.
        let model = makeModel()
        try await unlock(model, fixture("TestDatabase"))
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
        let entry = try XCTUnwrap(model.detail)
        let user = try XCTUnwrap(entry.fields.first { $0.name == "UserName" }?.value)
        model.copyField("UserName")
        XCTAssertEqual(pasteboard.string(forType: .string), user)
        model.copyField("Password")
        try await until("password copy") { model.clipboard.holdsSecret }
        XCTAssertEqual(model.copied, "Password")
        XCTAssertNotEqual(pasteboard.string(forType: .string), user)
        model.lock()
        XCTAssertNil(pasteboard.string(forType: .string))
        try await unlock(model, fixture("TestDatabase"))
        model.copyField("Password")
        model.lock()
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertNil(pasteboard.string(forType: .string))
    }

    func testInactivityFocusAndSystemLocks() async throws {
        let model = makeModel()
        model.autoLockInterval = 0.4
        try await unlock(model, fixture("TestDatabase"))
        for _ in 0..<8 {
            model.activity()
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        XCTAssertNotNil(model.info)
        try await until("inactivity lock") { model.info == nil }
        XCTAssertNil(model.detail)

        model.autoLockInterval = nil
        preferences.lockOnFocusLoss = true
        model.focusRecheck = 0.2
        var active = false
        model.isActive = { active }
        // A system prompt takes focus: no lock while it is open, but a switch
        // made during it locks once it is gone.
        try await unlock(model, fixture("TestDatabase"))
        await model.withSystemInteraction {
            model.focusLost()
            try? await Task.sleep(nanoseconds: 500_000_000)
        }
        XCTAssertNotNil(model.info)
        try await until("lock after the prompt") { model.info == nil }

        try await unlock(model, fixture("TestDatabase"))
        await model.withSystemInteraction {
            model.focusLost()
            try? await Task.sleep(nanoseconds: 100_000_000)
        }
        active = true
        model.focusReturned()
        try await Task.sleep(nanoseconds: 500_000_000)
        XCTAssertNotNil(model.info)

        model.focusLost()
        XCTAssertTrue(model.covered)
        try await until("focus lock") { model.info == nil }

        preferences.lockOnFocusLoss = false
        try await unlock(model, fixture("TestDatabase"))
        model.focusLost()
        preferences.lockOnSystemLock = false
        model.systemLocked()
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertNotNil(model.info)
        preferences.lockOnSystemLock = true
        model.systemLocked()
        try await until("system lock") { model.info == nil }
    }

    func testAutoLockWritesTheQueueOrARecoveryCopyAndSaysSoAfterUnlock() async throws {
        let model = makeModel()
        let url = try await makeVault(model)
        try addGroup(model, "Pending")
        model.autoLock("test")
        XCTAssertTrue(model.covered)
        XCTAssertFalse(model.editable)
        try await until("lock") { model.info == nil }
        XCTAssertTrue(try groupNames(url).contains("Pending"))
        XCTAssertTrue(preferences.notices.isEmpty)

        try await unlock(model, url)
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: folder.path)
        try addGroup(model, "Blocked")
        try await until("failure") { model.status?.state == .failed }
        model.beginEntry()
        model.draft?.fields["Title"] = "Typed, not applied"
        model.autoLock("Locked by the test.")
        XCTAssertNil(model.draft)
        try await until("lock") { model.info == nil }
        XCTAssertFalse(try groupNames(url).contains("Blocked"))
        let notice = try XCTUnwrap(preferences.notices.first)
        XCTAssertEqual(notice.vault, url.standardizedFileURL.path)
        let copy = URL(fileURLWithPath: try XCTUnwrap(notice.recovery))
        XCTAssertEqual(copy.deletingLastPathComponent().standardizedFileURL, recovery.standardizedFileURL)
        XCTAssertTrue(try groupNames(copy).contains("Blocked"))
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_RECOVERY"] {
            try FileManager.default.copyItem(at: copy, to: URL(fileURLWithPath: path))
        }
        let mode = try FileManager.default.attributesOfItem(atPath: copy.path)[.posixPermissions] as? Int
        XCTAssertEqual(mode, 0o600)
        let folderMode = try FileManager.default.attributesOfItem(atPath: recovery.path)[.posixPermissions] as? Int
        XCTAssertEqual(folderMode, 0o700)
        XCTAssertTrue(notice.reason.hasPrefix("Locked by the test."))
        // Told only once that database is unlocked again.
        XCTAssertNil(model.notice)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path)
        try await unlock(model, url)
        XCTAssertEqual(model.notice, notice)
        XCTAssertTrue(model.noticeText(notice).contains(copy.path))
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_SNAPSHOT"] {
            try await snapshot(model, to: URL(fileURLWithPath: path))
        }
        model.dismissNotice()
        XCTAssertNil(model.notice)
        XCTAssertTrue(preferences.notices.isEmpty)

        // A new database without a file: the copy is announced on the unlock
        // screen; when nothing can be written the notice says it was lost.
        model.lock()
        model.create("Never saved", password: "123")
        try addGroup(model, "Only in memory")
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: recovery.path)
        model.autoLock("Locked again.")
        try await until("lock") { model.info == nil }
        let lost = try XCTUnwrap(model.notice)
        XCTAssertNil(lost.vault)
        XCTAssertNil(lost.recovery)
        XCTAssertTrue(model.noticeText(lost).contains("were lost"))
    }

    func testAutoLockClearsSecretsAtOnceAndDoesNotWaitForASlowWrite() async throws {
        let preview = AttachmentPreview(root: folder.appendingPathComponent("previews"))
        preview.present = { _ in }
        let model = VaultModel(
            preferences: preferences, biometrics: biometrics, clipboard: SecretClipboard(pasteboard: pasteboard),
            preview: preview)
        let url = try await makeVault(model)
        let root = try XCTUnwrap(model.groups.first?.id)
        let reader = try XCTUnwrap(model.session)
        let entry = try reader.saveEntry(id: nil, parent: root, fields: ["Title": "Example"])
        let attachment = folder.appendingPathComponent("note.txt")
        try Data("note".utf8).write(to: attachment)
        _ = try reader.addAttachment(entryId: entry, name: "note.txt", path: attachment.path)
        let shown = try reader.previewAttachment(entryId: entry, name: "note.txt", root: preview.root.path)
        preview.show(URL(fileURLWithPath: shown))
        model.clipboard.copy("s3cret", secret: true, clearAfter: 0)

        // No time at all for the queue, whose write takes two KDF runs.
        model.autoLockWait = 0
        try addGroup(model, "Pending")
        model.autoLock("Locked by the test.")
        XCTAssertNotNil(model.info)
        XCTAssertNil(pasteboard.string(forType: .string))
        XCTAssertNil(preview.file)
        XCTAssertFalse(FileManager.default.fileExists(atPath: shown))
        try await until("lock") { model.info == nil }
        let notice = try XCTUnwrap(preferences.notices.first)
        let copy = URL(fileURLWithPath: try XCTUnwrap(notice.recovery))
        XCTAssertTrue(try groupNames(copy).contains("Pending"))
        // The file is whole, with or without the write that was under way.
        XCTAssertFalse(try groupNames(url).isEmpty)
    }

    func testTheNewestPasswordStaysInTheTouchIDStore() async throws {
        let model = makeModel()
        let url = try await makeVault(model)
        preferences.setTouchID(true, for: url)
        let count = biometrics.saves
        for number in 1...20 { model.credentialsCommitted(url, password: "new \(number)", keyFile: .keep) }
        try await until("saves") { self.biometrics.saves == count + 20 }
        XCTAssertEqual(biometrics.secrets[url.standardizedFileURL.path], "new 20")
        model.lock()
    }

    func testLockCloseAndQuitFromEveryScreen() async throws {
        let model = makeModel()
        // Unlock form: quitting needs nothing, locking clears it.
        model.selectFile(fixture("TestDatabase"))
        model.password = "123"
        var results: [Bool] = []
        model.requestExit(.quit) { results.append($0) }
        model.requestExit(.lock) { results.append($0) }
        XCTAssertEqual(results, [true, true])
        XCTAssertEqual(model.password, "")

        // While opening: the late result is dropped.
        model.selectFile(fixture("TestDatabase"))
        model.password = "123"
        model.unlock()
        model.autoLock("test")
        await model.openTask?.value
        XCTAssertNil(model.info)

        // Revealed field and open sheets.
        try await unlock(model, fixture("TestDatabase"))
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
        model.toggle("Password")
        await model.revealTask?.value
        XCTAssertNotNil(model.revealed)
        model.showSettings = true
        model.autoLock("test")
        XCTAssertNil(model.revealed)
        XCTAssertFalse(model.showSettings)
        try await until("lock") { model.info == nil }

        // An edited entry: the person may keep editing; an automatic lock
        // drops the draft without asking.
        let url = try await makeVault(model)
        model.beginEntry()
        model.draft?.fields["Title"] = "Draft"
        model.draftDecision = { .keep }
        results = []
        model.requestExit(.quit) { results.append($0) }
        XCTAssertEqual(results, [false])
        XCTAssertNotNil(model.draft)
        XCTAssertFalse(model.covered)
        model.draftDecision = { XCTFail("no question during an automatic lock"); return .keep }
        model.showRestore = true
        model.autoLock("test")
        XCTAssertFalse(model.showRestore)
        try await until("lock") { model.info == nil }

        // A conflict: one question, even when lock and quit are both asked.
        try await unlock(model, url)
        let other = VaultSession()
        _ = try other.openFile(path: url.path, password: "123", keyPath: nil)
        _ = try other.saveGroup(id: nil, parent: try XCTUnwrap(other.listGroups().first?.id), name: "Theirs")
        _ = try other.flush()
        other.lock()
        try addGroup(model, "Mine")
        try await until("conflict") { model.status?.state == .conflict }
        var asked = 0
        model.exitDecision = {
            asked += 1
            return .cancel
        }
        results = []
        model.requestExit(.close) { results.append($0) }
        XCTAssertEqual(results, [false])
        XCTAssertEqual(asked, 1)
        XCTAssertNotNil(model.info)
        // Lock waiting on a slow decision: a quit joins it.
        model.exitDecision = {
            asked += 1
            model.requestExit(.quit) { results.append($0) }
            return .discard
        }
        results = []
        model.requestExit(.lock) { results.append($0) }
        XCTAssertEqual(asked, 2)
        XCTAssertEqual(results, [true, true])
        XCTAssertNil(model.info)

        // Copy in progress: an automatic lock wins; the copy does not reopen
        // the session.
        try await unlock(model, url)
        model.saveCopy(folder.appendingPathComponent("copy.kdbx"))
        model.autoLock("test")
        await model.copyTask?.value
        try await until("lock") { model.info == nil }
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertNil(model.info)
    }

    func testTouchIDIsSavedAfterSuccessAndNeverUnlocksLate() async throws {
        let model = makeModel()
        let url = try await makeVault(model)
        model.lock()
        let account = url.standardizedFileURL.path
        model.selectFile(url)
        XCTAssertTrue(model.touchIDAvailable)
        XCTAssertFalse(model.touchIDEnabled)
        model.touchIDEnabled = true
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        try await until("saved for Touch ID") { self.preferences.touchID(for: url) }
        XCTAssertEqual(biometrics.secrets[account], "123")

        model.lock()
        model.selectFile(url)
        XCTAssertTrue(model.touchIDEnabled)
        model.unlockWithTouchID()
        await model.touchTask?.value
        await model.openTask?.value
        XCTAssertNotNil(model.info)
        XCTAssertEqual(biometrics.saves, 1)

        // New password: Touch ID follows once the file holds it.
        let failed = await model.changeKey(
            currentPassword: "123", currentKey: nil, newPassword: "456", keyFile: .keep)
        XCTAssertNil(failed)
        try await until("new password saved") { self.biometrics.secrets[account] == "456" }
        XCTAssertEqual(try groupNames(url, "456").isEmpty, false)

        // A lock or another file while the prompt is open drops the result.
        biometrics.prompt = 300_000_000
        model.lock()
        model.selectFile(url)
        model.unlockWithTouchID()
        XCTAssertTrue(model.opening)
        model.lock()
        await model.touchTask?.value
        try await Task.sleep(nanoseconds: 100_000_000)
        XCTAssertNil(model.info)
        XCTAssertEqual(model.password, "")
        model.selectFile(url)
        model.unlockWithTouchID()
        model.selectFile(fixture("TestDatabase"))
        await model.touchTask?.value
        XCTAssertNil(model.info)
        XCTAssertEqual(model.password, "")
        biometrics.prompt = 0

        // Cancel says nothing; a missing item turns the button off.
        model.selectFile(url)
        biometrics.loadError = .cancelled
        model.unlockWithTouchID()
        await model.touchTask?.value
        XCTAssertNil(model.error)
        XCTAssertFalse(model.opening)
        XCTAssertTrue(model.touchIDEnabled)
        biometrics.loadError = .missing
        model.unlockWithTouchID()
        await model.touchTask?.value
        XCTAssertNotNil(model.error)
        XCTAssertFalse(model.touchIDEnabled)
        XCTAssertFalse(preferences.touchID(for: url))
        biometrics.loadError = nil

        // An outdated saved password is removed.
        biometrics.secrets[account] = "123"
        preferences.setTouchID(true, for: url)
        model.selectFile(url)
        model.unlockWithTouchID()
        await model.touchTask?.value
        await model.openTask?.value
        XCTAssertNil(model.info)
        XCTAssertNil(biometrics.secrets[account])
        XCTAssertFalse(model.touchIDEnabled)
        XCTAssertEqual(model.password, "")

        // Turning it off on unlock removes the saved password.
        model.touchIDEnabled = true
        model.password = "456"
        model.unlock()
        await model.openTask?.value
        try await until("saved") { self.biometrics.secrets[account] == "456" }
        model.lock()
        model.selectFile(url)
        model.touchIDEnabled = false
        model.password = "456"
        model.unlock()
        await model.openTask?.value
        XCTAssertNil(biometrics.secrets[account])
        XCTAssertFalse(preferences.touchID(for: url))
        biometrics.available = false
        model.lock()
        model.selectFile(url)
        XCTAssertFalse(model.touchIDAvailable)
    }

    func testKeyFileBindingFollowsSuccessfulWrites() async throws {
        let model = makeModel()
        let url = try await makeVault(model)
        let key = folder.appendingPathComponent("vault.key")
        try Data(repeating: 42, count: 32).write(to: key)
        let failed = await model.changeKey(
            currentPassword: "123", currentKey: nil, newPassword: nil, keyFile: .replace(path: key.path))
        XCTAssertNil(failed)
        try await until("written") { model.status?.state == .saved && model.status?.credentialsPending == false }
        try await until("bound") { self.preferences.keyFile(for: url) == key }
        model.lock()
        model.selectFile(url)
        XCTAssertEqual(model.keyFile, key)
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        XCTAssertNotNil(model.info)
    }

    func testMinimisingCoversTheWindowAndNoStateIsRestored() async throws {
        let app = NSApplication.shared
        let previousMenu = app.mainMenu
        let previousWindows = app.windowsMenu
        let model = makeModel()
        let delegate = NativeApplication(model: model)
        defer {
            delegate.stopWatching()
            delegate.window?.orderOut(nil)
            app.mainMenu = previousMenu
            app.windowsMenu = previousWindows
        }
        delegate.applicationDidFinishLaunching(Notification(name: NSApplication.didFinishLaunchingNotification))
        let window = try XCTUnwrap(delegate.window)
        XCTAssertFalse(window.isRestorable)
        try await unlock(model, fixture("TestDatabase"))
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
        model.toggle("Password")
        await model.revealTask?.value
        XCTAssertNotNil(model.revealed)
        delegate.windowWillMiniaturize(Notification(name: NSWindow.willMiniaturizeNotification))
        XCTAssertTrue(delegate.covered)
        XCTAssertNil(model.revealed)
        XCTAssertNotNil(model.info)
        delegate.windowDidDeminiaturize(Notification(name: NSWindow.didDeminiaturizeNotification))
        XCTAssertFalse(delegate.covered)

        preferences.lockOnFocusLoss = true
        delegate.windowWillMiniaturize(Notification(name: NSWindow.willMiniaturizeNotification))
        try await until("lock") { model.info == nil }
        delegate.windowDidDeminiaturize(Notification(name: NSWindow.didDeminiaturizeNotification))
        preferences.lockOnFocusLoss = false

        // Typed text does not survive the lock in undo history.
        let undo = try XCTUnwrap(window.undoManager)
        undo.registerUndo(withTarget: self) { _ in }
        XCTAssertTrue(undo.canUndo)
        model.lock()
        XCTAssertFalse(undo.canUndo)

        // Quit with an unwritten change answers later, once.
        let url = try await makeVault(model)
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: folder.path)
        try addGroup(model, "Blocked")
        try await until("failure") { model.status?.state == .failed }
        model.exitDecision = { .cancel }
        XCTAssertEqual(delegate.applicationShouldTerminate(app), .terminateCancel)
        XCTAssertNotNil(model.info)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path)
        model.retrySave()
        try await until("saved") { model.status?.state == .saved }
        XCTAssertEqual(delegate.applicationShouldTerminate(app), .terminateNow)
        XCTAssertTrue(try groupNames(url).contains("Blocked"))
    }

    func testPreferencesImportReadsOnlyAppSettings() throws {
        let storage = folder.appendingPathComponent("WebsiteData/Default/a/a/LocalStorage")
        try FileManager.default.createDirectory(at: storage, withIntermediateDirectories: true)
        let file = storage.appendingPathComponent("localstorage.sqlite3")
        var db: OpaquePointer?
        XCTAssertEqual(sqlite3_open(file.path, &db), SQLITE_OK)
        sqlite3_exec(db, "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB NOT NULL)", nil, nil, nil)
        let rows = [
            ("kivarion-autolock-timeout", "5"), ("kivarion-lock-on-focus-loss", "true"),
            ("kivarion-clipboard-timeout", "45"), ("kivarion-biometrics-/tmp/x.kdbx", "true"),
            ("kivarion-download-site-icons", "true"), ("kivarion-theme","dark"), ("kivarion-backup-depth","6"),
            ("kivarion-sort-by", "date"), ("kivarion-sort-desc", "true"),
            ("kivarion-password-generator-options", #"{"length":32,"symbols":false,"numbers":true}"#),
        ]
        for (key, value) in rows {
            var statement: OpaquePointer?
            sqlite3_prepare_v2(db, "INSERT INTO ItemTable VALUES (?, ?)", -1, &statement, nil)
            let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
            sqlite3_bind_text(statement, 1, key, -1, transient)
            let data = try XCTUnwrap(value.data(using: .utf16LittleEndian))
            _ = data.withUnsafeBytes { sqlite3_bind_blob(statement, 2, $0.baseAddress, Int32(data.count), transient) }
            XCTAssertEqual(sqlite3_step(statement), SQLITE_DONE)
            sqlite3_finalize(statement)
        }
        sqlite3_close(db)
        let before = try Data(contentsOf: file)
        let imported = preferences.importLegacy(from: folder.appendingPathComponent("WebsiteData"))
        XCTAssertEqual(imported.count, 8)
        XCTAssertEqual(preferences.order, EntryOrder(field: .created, descending: true))
        XCTAssertEqual(preferences.theme, .dark)
        XCTAssertEqual(preferences.backupDepth, 6)
        XCTAssertTrue(preferences.downloadSiteIcons)
        XCTAssertEqual(preferences.generator.length, 32)
        XCTAssertFalse(preferences.generator.symbols)
        XCTAssertTrue(preferences.generator.digits && preferences.generator.upper)
        XCTAssertEqual(preferences.autoLockMinutes, 5)
        XCTAssertTrue(preferences.lockOnFocusLoss)
        XCTAssertEqual(preferences.clipboardSeconds, 45)
        XCTAssertFalse(preferences.touchID(for: URL(fileURLWithPath: "/tmp/x.kdbx")))
        XCTAssertEqual(try Data(contentsOf: file), before)
        XCTAssertTrue(preferences.importLegacy(from: folder.appendingPathComponent("missing")).isEmpty)
        preferences.autoLockMinutes = 99_999
        XCTAssertEqual(preferences.autoLockMinutes, 1440)
        preferences.clipboardSeconds = -3
        XCTAssertEqual(preferences.clipboardSeconds, 0)
    }

    /// The real keychain code against a throwaway file keychain: items of
    /// Kivarion 1.8 (service "Kivarion") are never matched or removed.
    @available(macOS, deprecated: 10.10, message: "creates a file keychain")
    func testKeychainItemsStayInTheirOwnService() async throws {
        var keychain: SecKeychain?
        let path = folder.appendingPathComponent("test.keychain-db").path
        XCTAssertEqual(SecKeychainCreate(path, 4, "test", false, nil, &keychain), errSecSuccess)
        let chain = try XCTUnwrap(keychain)
        defer { SecKeychainDelete(chain) }
        let prompts = Box(0)
        let refuse = Box(false)
        // A service of its own: even a query that ignored the file keychain
        // would not reach the items of an installed build.
        let store = KeychainBiometrics(
            service: KeychainBiometrics.service + ".tests", keychain: chain,
            authorize: { _ in
                prompts.value += 1
                if refuse.value { throw BiometricError.cancelled }
            }, biometrics: { true })
        let old: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "Kivarion",
            kSecAttrAccount as String: "/vault.kdbx", kSecValueData as String: Data("old".utf8),
            kSecUseKeychain as String: chain,
        ]
        XCTAssertEqual(SecItemAdd(old as CFDictionary, nil), errSecSuccess)
        do {
            _ = try await store.load(account: "/vault.kdbx")
            XCTFail("found an item of another service")
        } catch { XCTAssertEqual(error as? BiometricError, .missing) }
        try await store.save("123", account: "/vault.kdbx")
        try await store.save("456", account: "/vault.kdbx")
        let loaded = try await store.load(account: "/vault.kdbx")
        XCTAssertEqual(loaded, "456")
        XCTAssertEqual(prompts.value, 3)
        refuse.value = true
        do {
            _ = try await store.load(account: "/vault.kdbx")
            XCTFail("read without confirmation")
        } catch { XCTAssertEqual(error as? BiometricError, .cancelled) }
        do {
            try await store.save("789", account: "/other.kdbx")
            XCTFail("saved without confirmation")
        } catch { XCTAssertEqual(error as? BiometricError, .cancelled) }
        refuse.value = false
        try await store.save("789", account: "/other.kdbx")
        store.deleteAll()
        for account in ["/vault.kdbx", "/other.kdbx"] {
            do {
                _ = try await store.load(account: account)
                XCTFail("not removed")
            } catch { XCTAssertEqual(error as? BiometricError, .missing) }
        }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "Kivarion",
            kSecMatchSearchList as String: [chain], kSecReturnData as String: true,
        ]
        var result: CFTypeRef?
        XCTAssertEqual(SecItemCopyMatching(query as CFDictionary, &result), errSecSuccess)
        XCTAssertEqual(result as? Data, Data("old".utf8))
    }
}

final class Box<T>: @unchecked Sendable {
    var value: T
    init(_ value: T) { self.value = value }
}
