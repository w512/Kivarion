import AppKit
import SwiftUI
import XCTest

@testable import KivarionNative

extension VaultModel {
    /// Waits for the Rust queue like the lock path does, without locking.
    func flushed() async -> SaveStatus? {
        guard let reader = session else { return nil }
        let status = try? await Task.detached { try reader.flush() }.value
        if let status { apply(status) }
        return status
    }
}

@MainActor
final class EditingTests: XCTestCase {
    func settle(_ model: VaultModel) async {
        await model.copyTask?.value
        await model.listTask?.value
        await model.detailTask?.value
    }

    func testUpgradeAndSaveCopy() async throws {
        let source = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent(
            "../../../fixtures/TestDatabase.kdbx"
        ).standardizedFileURL
        let original = try Data(contentsOf: source)
        let model = VaultModel()
        model.selectFile(source)
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        await settle(model)
        let old = try XCTUnwrap(model.info)
        XCTAssertTrue(old.readOnly && old.canConvert)
        XCTAssertEqual(model.saveLabel, "KDBX 4.0")
        // Without consent nothing starts and the file stays as it is.
        model.convertDecision = { .cancel }
        model.beginEntry()
        XCTAssertNil(model.draft)
        XCTAssertEqual(model.info?.sessionId, old.sessionId)
        model.saveCopy(source)
        await settle(model)
        XCTAssertEqual(model.info?.sessionId, old.sessionId)
        XCTAssertNotNil(model.error)
        let output = ProcessInfo.processInfo.environment["NATIVE_TEST_COPY"]
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let upgraded = folder.appendingPathComponent("upgraded.kdbx")
        model.saveCopy(upgraded)
        await settle(model)
        XCTAssertEqual(model.file, upgraded)
        XCTAssertTrue(model.editable)
        XCTAssertNotEqual(model.info?.sessionId, old.sessionId)
        let before = try Data(contentsOf: upgraded)
        let parent = try XCTUnwrap(model.parentID)
        model.saveGroup(nil, parent: parent, name: "Native verification")
        await settle(model)
        let group = try XCTUnwrap(model.groupID)
        XCTAssertNotEqual(group, parent)
        model.beginEntry()
        model.draft?.fields = ["Title": "First title", "UserName": "native", "Password": "dummy-123"]
        XCTAssertTrue(model.resolveDraft(.save))
        await settle(model)
        let item = try XCTUnwrap(model.detail)
        model.beginEntry(item)
        XCTAssertNil(model.draft?.fields["Password"])
        model.draft?.fields["Title"] = "Native verification entry"
        model.draft?.fields["Notes"] = "Updated"
        XCTAssertTrue(model.resolveDraft(.save))
        await settle(model)
        XCTAssertEqual(model.detail?.historyCount, 1)
        // The 4.1 copy is now the autosave target: edits reach it, the
        // version before them is its first backup.
        let flushed = await model.flushed()
        XCTAssertEqual(flushed?.state, .saved)
        XCTAssertFalse(model.dirty)
        XCTAssertNotEqual(try Data(contentsOf: upgraded), before)
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: upgraded.path + ".bak")), before)
        let currentID = model.info?.sessionId
        model.saveCopy(upgraded)
        await settle(model)
        XCTAssertNotNil(model.error)
        XCTAssertEqual(model.info?.sessionId, currentID)
        XCTAssertEqual(model.detail?.row.id, item.row.id)
        let destination =
            output.map { URL(fileURLWithPath: $0) } ?? folder.appendingPathComponent("edited.kdbx")
        model.saveCopy(destination)
        XCTAssertTrue(model.saving)
        XCTAssertFalse(model.resolveDraft())
        await settle(model)
        XCTAssertFalse(model.dirty)
        XCTAssertEqual(model.file, destination)
        XCTAssertEqual(model.detail?.historyCount, 1)
        XCTAssertEqual(model.detail?.row.title, "Native verification entry")
        XCTAssertTrue(try Data(contentsOf: source) == original)
        model.lock()
    }

    func testOldFileIsConvertedInPlace() async throws {
        let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent(
            "../../../fixtures/TestDatabase.kdbx"
        ).standardizedFileURL
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let url = folder.appendingPathComponent("old.kdbx")
        let original = try Data(contentsOf: fixture)
        try original.write(to: url)
        let model = VaultModel()
        defer { model.preferences.setConverts(false, for: url) }
        var asked = 0
        func open() async {
            model.selectFile(url)
            model.password = "123"
            model.unlock()
            await model.openTask?.value
            await settle(model)
        }
        func add(_ title: String) async {
            model.selectGroup(model.groups.first?.id)
            await settle(model)
            model.beginEntry()
            model.draft?.fields["Title"] = title
            XCTAssertTrue(model.resolveDraft(.save))
            await settle(model)
            let flushed = await model.flushed()
            XCTAssertEqual(flushed?.state, .saved)
        }

        await open()
        model.convertDecision = {
            asked += 1
            return .convert
        }
        model.beginEntry()
        XCTAssertNotNil(model.draft)
        XCTAssertEqual(model.info?.canConvert, false)
        // Agreeing alone writes nothing.
        XCTAssertTrue(model.resolveDraft(.discard))
        XCTAssertEqual(try Data(contentsOf: url), original)
        await add("Converted")
        XCTAssertEqual(try Data(contentsOf: url)[8], 1)
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: url.path + ".bak")), original)
        XCTAssertEqual(model.saveLabel, "Saved")
        model.lock()

        // Another client writes 4.0 back: no second question, no write on open.
        try original.write(to: url)
        await open()
        XCTAssertTrue(model.info?.readOnly == false && model.status?.autosave == true)
        XCTAssertEqual(try Data(contentsOf: url), original)
        await add("Again")
        XCTAssertEqual(try Data(contentsOf: url)[8], 1)
        XCTAssertEqual(asked, 1)
        model.lock()
    }

    func testDraftNavigationAndNewDatabase() async throws {
        _ = NSApplication.shared
        let model = VaultModel()
        model.create("Example", password: "123")
        await settle(model)
        XCTAssertTrue(model.dirty && model.editable)
        let root = try XCTUnwrap(model.parentID)
        model.beginEntry()
        model.draft?.fields["Title"] = "Draft"
        model.draftDecision = { .keep }
        model.selectGroup(root)
        model.settings()
        model.selectEntry(nil)
        model.search("abc")
        XCTAssertNil(model.groupID)
        XCTAssertTrue(model.query.isEmpty)
        XCTAssertFalse(model.showSettings)
        XCTAssertTrue(model.draft?.changed == true)
        model.draftDecision = { .discard }
        model.settings()
        XCTAssertTrue(model.showSettings)
        model.showSettings = false
        XCTAssertNil(model.draft)
        XCTAssertTrue(model.rows.isEmpty)
        model.beginEntry()
        model.draft?.fields = [
            "Title": "Native example", "Password": "dummy", "UserName": "user@example.com",
        ]
        model.draftDecision = { .save }
        model.selectGroup(root)
        await settle(model)
        XCTAssertNil(model.entryID)
        model.selectEntry(model.rows.first?.id)
        await settle(model)
        let entry = try XCTUnwrap(model.detail)
        XCTAssertEqual(entry.row.title, "Native example")
        XCTAssertEqual(entry.historyCount, 0)
        model.saveGroup(nil, parent: root, name: "Personal")
        await settle(model)
        let target = try XCTUnwrap(model.groupID)
        model.saveGroup(target, parent: root, name: "Work")
        await settle(model)
        XCTAssertEqual(model.currentGroup?.name, "Work")
        model.relocate(entry.row.id, group: false, action: .move(target: target))
        await settle(model)
        XCTAssertEqual(model.detail?.row.groupId, target)
        model.beginEntry(model.detail)
        model.draft?.fields["Notes"] = "Edited in memory"
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1140, height: 730), styleMask: [.titled, .resizable],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let host = NSHostingView(rootView: NativeRoot(model: model))
        let content = try XCTUnwrap(window.contentView)
        host.frame = content.bounds
        host.autoresizingMask = [.width, .height]
        content.addSubview(host)
        window.orderBack(nil)
        try await Task.sleep(nanoseconds: 220_000_000)
        host.layoutSubtreeIfNeeded()
        XCTAssertNotNil(model.draft)
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_EDITOR"] {
            let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
        }
        model.settings()
        await settle(model)
        XCTAssertEqual(model.detail?.historyCount, 1)
        model.showSettings = false
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_NEW"] {
            model.saveCopy(URL(fileURLWithPath: path))
            await settle(model)
            XCTAssertFalse(model.dirty)
        }
        model.lock()
        XCTAssertNil(model.draft)
    }
}
