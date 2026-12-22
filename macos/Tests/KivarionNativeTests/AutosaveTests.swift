import AppKit
import SwiftUI
import XCTest

@testable import KivarionNative

@MainActor
final class AutosaveTests: XCTestCase {
    private var folder: URL!

    override func setUp() async throws {
        _ = NSApplication.shared
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    }

    override func tearDown() async throws {
        try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path)
        try? FileManager.default.removeItem(at: folder)
    }

    private func setWritable(_ writable: Bool) throws {
        try FileManager.default.setAttributes(
            [.posixPermissions: writable ? 0o700 : 0o500], ofItemAtPath: folder.path)
    }

    /// A new database written once as a copy: from then on it saves itself.
    private func makeVault(_ url: URL) async throws -> VaultModel {
        let model = VaultModel()
        model.create("Autosave", password: "123")
        XCTAssertEqual(model.status?.state, .unsaved)
        model.saveCopy(url)
        await model.copyTask?.value
        XCTAssertEqual(model.file, url)
        XCTAssertEqual(model.status?.state, .saved)
        XCTAssertEqual(model.status?.autosave, true)
        XCTAssertEqual(model.saveLabel, "Saved")
        return model
    }

    @discardableResult
    private func waitFor(
        _ model: VaultModel, _ what: String, _ done: (SaveStatus) -> Bool
    ) async throws -> SaveStatus {
        for _ in 0..<600 {
            if let status = model.status, done(status) { return status }
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        XCTFail("Timed out waiting for \(what): \(String(describing: model.status?.state))")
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
        try await Task.sleep(nanoseconds: 300_000_000)
        host.layoutSubtreeIfNeeded()
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try bitmap.representation(using: .png, properties: [:])?.write(to: file)
    }

    private func groupNames(_ url: URL, _ password: String) async throws -> [String] {
        let reader = VaultReader()
        defer { reader.lock() }
        _ = try await reader.openVault(file: url, password: password)
        return try reader.listGroups().map(\.name)
    }

    private func addGroup(_ model: VaultModel, _ name: String) throws {
        let root = try XCTUnwrap(model.groups.first?.id)
        model.saveGroup(nil, parent: root, name: name)
        XCTAssertNil(model.error)
    }

    func testConflictFailureReloadAndLockFlush() async throws {
        let url = folder.appendingPathComponent("autosave.kdbx")
        let model = try await makeVault(url)
        let first = try Data(contentsOf: url)

        try addGroup(model, "Mine 1")
        XCTAssertTrue(model.dirty)
        try await waitFor(model, "first save") { $0.state == .saved }
        let names1 = try await groupNames(url, "123")
        XCTAssertTrue(names1.contains("Mine 1"))
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: url.path + ".bak")), first)

        // Another client writes the same file.
        let other = VaultSession()
        _ = try other.openFile(path: url.path, password: "123", keyPath: nil)
        let otherRoot = try XCTUnwrap(other.listGroups().first?.id)
        _ = try other.saveGroup(id: nil, parent: otherRoot, name: "Theirs")
        XCTAssertEqual(try other.flush().state, .saved)
        other.lock()
        let theirs = try Data(contentsOf: url)

        try addGroup(model, "Mine 2")
        let conflict = try await waitFor(model, "conflict") { $0.state == .conflict }
        XCTAssertEqual(conflict.problem, .conflict)
        XCTAssertEqual(model.saveLabel, "Conflict")
        XCTAssertNotNil(model.problemText)
        XCTAssertEqual(try Data(contentsOf: url), theirs)
        XCTAssertTrue(model.dirty)
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_CONFLICT"] {
            try await snapshot(model, to: URL(fileURLWithPath: path))
        }

        // Keep the file: discard local changes and read it again.
        model.confirm = { _, _ in true }
        await model.reloadFromDisk()
        XCTAssertEqual(model.status?.state, .saved)
        XCTAssertTrue(model.groups.contains { $0.name == "Theirs" })
        XCTAssertFalse(model.groups.contains { $0.name == "Mine 2" })
        XCTAssertEqual(try Data(contentsOf: url), theirs)

        // A write error is shown and never retried by itself.
        try setWritable(false)
        try addGroup(model, "Blocked")
        let failed = try await waitFor(model, "failure") { $0.state == .failed }
        XCTAssertEqual(failed.problem, .access)
        XCTAssertEqual(try Data(contentsOf: url), theirs)
        var asked = 0
        model.exitDecision = {
            asked += 1
            return .cancel
        }
        var quit: [Bool] = []
        model.requestExit(.quit) { quit.append($0) }
        XCTAssertEqual(quit, [false])
        XCTAssertEqual(asked, 1)
        XCTAssertNotNil(model.info)
        XCTAssertFalse(model.covered)
        try await Task.sleep(nanoseconds: 500_000_000)
        XCTAssertEqual(model.status?.state, .failed)
        try setWritable(true)
        model.retrySave()
        try await waitFor(model, "retry") { $0.state == .saved }
        let names2 = try await groupNames(url, "123")
        XCTAssertTrue(names2.contains("Blocked"))

        // Lock right after an edit: the queue is flushed first.
        try addGroup(model, "Last")
        model.requestLock()
        XCTAssertNotNil(model.busy)
        XCTAssertTrue(model.covered)
        XCTAssertFalse(model.editable)
        for _ in 0..<600 where model.info != nil { try await Task.sleep(nanoseconds: 50_000_000) }
        XCTAssertNil(model.info)
        let names3 = try await groupNames(url, "123")
        XCTAssertTrue(names3.contains("Last"))
    }

    func testKeyChangeAfterSuccessAndRestore() async throws {
        let url =
            ProcessInfo.processInfo.environment["NATIVE_TEST_AUTOSAVE"].map { URL(fileURLWithPath: $0) }
            ?? folder.appendingPathComponent("key.kdbx")
        let model = try await makeVault(url)
        try addGroup(model, "Before key change")
        try await waitFor(model, "first save") { $0.state == .saved }
        var committed: [(URL, Bool)] = []
        model.credentialsSaved = { committed.append(($0, $1)) }

        let wrong = await model.changeKey(
            currentPassword: "wrong", currentKey: nil, newPassword: "456", keyFile: .keep)
        XCTAssertNotNil(wrong)
        let noChange = await model.changeKey(
            currentPassword: "123", currentKey: nil, newPassword: nil, keyFile: .remove)
        XCTAssertNil(noChange)
        XCTAssertEqual(model.status?.revision, model.status?.saved)

        // The write with the new key fails: the old key still opens the file
        // and nothing is bound to the new one.
        if url.deletingLastPathComponent().standardizedFileURL == folder.standardizedFileURL {
            try setWritable(false)
            let failedChange = await model.changeKey(
                currentPassword: "123", currentKey: nil, newPassword: "456", keyFile: .keep)
            XCTAssertNil(failedChange)
            let failed = try await waitFor(model, "failed key change") { $0.state == .failed }
            XCTAssertTrue(failed.credentialsPending)
            XCTAssertTrue(committed.isEmpty)
            let names4 = try await groupNames(url, "123")
            XCTAssertTrue(names4.contains("Before key change"))
            model.confirm = { _, _ in true }
            await model.reloadFromDisk()
            XCTAssertEqual(model.status?.state, .saved)
            XCTAssertEqual(model.status?.credentialsPending, false)
            XCTAssertTrue(model.afterSave.isEmpty)
            XCTAssertTrue(committed.isEmpty)
            try setWritable(true)
        }

        let changed = await model.changeKey(
            currentPassword: "123", currentKey: nil, newPassword: "456", keyFile: .keep)
        XCTAssertNil(changed)
        try await waitFor(model, "key change") { $0.state == .saved && !$0.credentialsPending }
        XCTAssertEqual(committed.count, 1)
        XCTAssertEqual(committed.first?.0, url)
        XCTAssertEqual(committed.first?.1, false)
        let names5 = try await groupNames(url, "456")
        XCTAssertTrue(names5.contains("Before key change"))
        do {
            _ = try await groupNames(url, "123")
            XCTFail("the old password still opens the file")
        } catch { XCTAssertEqual(error as? VaultError, .Credentials) }

        // The oldest backup predates the group and the key change.
        let backups = model.listBackups()
        XCTAssertGreaterThanOrEqual(backups.count, 2)
        let oldest = try XCTUnwrap(backups.last)
        model.confirm = { _, _ in true }
        let refused = await model.restore(oldest, password: nil, keyFile: nil)
        XCTAssertNotNil(refused)
        let restored = await model.restore(oldest, password: "123", keyFile: nil)
        XCTAssertNil(restored)
        try await waitFor(model, "restore") { $0.state == .saved }
        XCTAssertFalse(model.groups.contains { $0.name == "Before key change" })
        let names = try await groupNames(url, "456")
        XCTAssertFalse(names.contains("Before key change"))
        try addGroup(model, "Autosaved after restore")
        try await waitFor(model, "after restore") { $0.state == .saved }
        XCTAssertEqual(committed.count, 1)
        model.lock()
        let names6 = try await groupNames(url, "456")
        XCTAssertTrue(names6.contains("Autosaved after restore"))
    }
}
