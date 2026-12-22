import AppKit
import SwiftUI
import XCTest

@testable import KivarionNative

@MainActor
final class BrowserTests: XCTestCase {
    private func fixture(_ name: String) -> URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../fixtures/\(name).kdbx").standardizedFileURL
    }

    private func waitForList(_ model: VaultModel) async {
        await model.listTask?.value
        await model.detailTask?.value
    }

    private func open(_ name: String) async throws -> VaultModel {
        let model = VaultModel()
        model.selectFile(fixture(name))
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        await waitForList(model)
        XCTAssertEqual(model.info?.readOnly, model.info?.format != "KDBX4.1")
        XCTAssertTrue(model.password.isEmpty)
        return model
    }

    func testWrongPasswordAndCancelledOpen() async throws {
        let model = VaultModel()
        model.selectFile(fixture("Kivarion-1.8.1"))
        model.password = "incorrect"
        model.unlock()
        await model.openTask?.value
        XCTAssertNotNil(model.error)
        XCTAssertTrue(model.password == "incorrect")
        model.selectFile(fixture("TestDatabase"))
        XCTAssertTrue(model.password.isEmpty)
        model.password = "123"
        model.unlock()
        let oldTask = model.openTask
        model.lock()
        await oldTask?.value
        XCTAssertNil(model.info)
        XCTAssertTrue(model.groups.isEmpty && model.password.isEmpty)
    }

    func testKeyFileAndReveal() async throws {
        let model = VaultModel()
        let key = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data(repeating: 42, count: 32).write(to: key)
        defer { try? FileManager.default.removeItem(at: key) }
        model.selectFile(fixture("SwiftPaired"))
        model.password = "123"
        model.keyFile = key
        model.unlock()
        await model.openTask?.value
        await waitForList(model)
        XCTAssertNotNil(model.detail)
        XCTAssertNil(model.keyFile)
        XCTAssertTrue(model.detail?.fields.first(where: { $0.name == "PIN" })?.value == nil)
        model.toggle("PIN")
        await model.revealTask?.value
        XCTAssertTrue(model.revealed?.value == "0123")
        model.toggle("PIN")
        XCTAssertNil(model.revealed)
        model.lock()
        model.selectFile(fixture("SwiftKeyOnly"))
        for _ in 0..<2 {
            model.keyFile = key
            model.unlock()
            await model.openTask?.value
            await waitForList(model)
            XCTAssertNotNil(model.detail)
            XCTAssertNil(model.keyFile)
            model.lock()
        }
    }

    func testLargeSearchAndSelection() async throws {
        let model = try await open("SwiftLarge")
        XCTAssertEqual(model.rows.count, 5000)
        let first = try XCTUnwrap(model.rows.first)
        model.toggle("Password")
        await model.revealTask?.value
        XCTAssertNotNil(model.revealed)
        model.selectEntry(model.rows.last?.id)
        XCTAssertNil(model.revealed)
        await model.detailTask?.value
        XCTAssertNotEqual(model.detail?.row.id, first.id)
        model.search("Test 2")
        let start = ContinuousClock.now
        model.search("TEST 4999")
        XCTAssertTrue(model.loading && model.rows.isEmpty)
        await waitForList(model)
        XCTAssertGreaterThanOrEqual(start.duration(to: .now), .milliseconds(145))
        XCTAssertEqual(model.rows.count, 1)
        XCTAssertEqual(model.rows.first?.title, "Test 4999")
        model.search("synthetic-4999")
        await waitForList(model)
        XCTAssertTrue(model.rows.isEmpty)
        model.search("Test 3")
        model.selectGroup(first.groupId)
        await waitForList(model)
        XCTAssertTrue(model.query.isEmpty)
        XCTAssertEqual(model.rows.count, 5000)
        model.toggle("Password")
        let pending = model.revealTask
        model.lock()
        await pending?.value
        XCTAssertNil(model.revealed)
        XCTAssertNil(model.detail)
        XCTAssertTrue(model.rows.isEmpty && model.groups.isEmpty)
    }

    private func descendants(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap(descendants)
    }

    private func settle(_ window: NSWindow) async throws {
        window.contentView?.layoutSubtreeIfNeeded()
        try await Task.sleep(nanoseconds: 160_000_000)
        window.contentView?.layoutSubtreeIfNeeded()
    }

    func testCloseReopenAndTerminate() async throws {
        let app = NSApplication.shared
        let previousMenu = app.mainMenu
        let previousWindows = app.windowsMenu
        let delegate = NativeApplication()
        defer {
            delegate.window?.orderOut(nil)
            app.mainMenu = previousMenu
            app.windowsMenu = previousWindows
        }
        delegate.applicationDidFinishLaunching(
            Notification(name: NSApplication.didFinishLaunchingNotification))
        let window = try XCTUnwrap(delegate.window)
        let model = delegate.model
        model.selectFile(fixture("SwiftLarge"))
        model.password = "123"
        window.performClose(nil)
        XCTAssertFalse(window.isVisible)
        XCTAssertTrue(model.password.isEmpty)
        _ = delegate.applicationShouldHandleReopen(app, hasVisibleWindows: false)
        XCTAssertTrue(window.isVisible)
        model.selectFile(fixture("SwiftLarge"))
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        await waitForList(model)
        model.toggle("Password")
        await model.revealTask?.value
        XCTAssertNotNil(model.revealed)
        window.performClose(nil)
        XCTAssertFalse(window.isVisible)
        XCTAssertNil(model.revealed)
        _ = delegate.applicationShouldHandleReopen(app, hasVisibleWindows: false)
        XCTAssertTrue(window.isVisible)
        XCTAssertNotNil(model.detail)
        delegate.applicationWillTerminate(Notification(name: NSApplication.willTerminateNotification))
        XCTAssertNil(model.info)
        XCTAssertNil(model.detail)
    }

    func testNativeColumnsAndKeyboard() async throws {
        _ = NSApplication.shared
        for name in ["TestDatabase", "SwiftLarge"] {
            let url = fixture(name)
            let original = try Data(contentsOf: url)
            let model = try await open(name)
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 1140, height: 730),
                styleMask: [.titled, .resizable], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            let host = NSHostingView(rootView: NativeRoot(model: model))
            let content = try XCTUnwrap(window.contentView)
            host.frame = content.bounds
            host.autoresizingMask = [.width, .height]
            content.addSubview(host)
            defer { window.close() }
            window.orderBack(nil)
            try await settle(window)
            if name == "SwiftLarge", let path = ProcessInfo.processInfo.environment["NATIVE_TEST_PREVIEW"] {
                let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bitmap)
                try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
            }
            let tables = descendants(host).compactMap { $0 as? NSTableView }
            let tree = try XCTUnwrap(tables.compactMap { $0 as? NSOutlineView }.first)
            let table = try XCTUnwrap(tables.first { !($0 is NSOutlineView) })
            XCTAssertEqual(tree.numberOfRows, model.groups.count + 1)
            XCTAssertEqual(table.numberOfRows, model.rows.count)
            XCTAssertGreaterThan(table.bounds.width, 180)
            XCTAssertGreaterThan(tree.bounds.width, 130)
            if let parent = (0..<tree.numberOfRows).compactMap({ tree.item(atRow: $0) }).first(where: {
                tree.isExpandable($0)
            }) {
                tree.collapseItem(parent)
                XCTAssertLessThan(tree.numberOfRows, model.groups.count + 1)
                tree.expandItem(parent, expandChildren: true)
                XCTAssertEqual(tree.numberOfRows, model.groups.count + 1)
            }
            let event = try XCTUnwrap(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero,
                    modifierFlags: [.function, .numericPad], timestamp: 0, windowNumber: window.windowNumber,
                    context: nil, characters: "\u{F701}", charactersIgnoringModifiers: "\u{F701}",
                    isARepeat: false, keyCode: 125))
            window.makeFirstResponder(tree)
            tree.keyDown(with: event)
            await waitForList(model)
            XCTAssertEqual(model.groupID, model.groups.first?.id)
            model.selectGroup(nil)
            await waitForList(model)
            try await settle(window)
            XCTAssertEqual(tree.selectedRow, 0)
            let second = try XCTUnwrap(model.rows.dropFirst().first)
            window.makeFirstResponder(table)
            table.keyDown(with: event)
            await model.detailTask?.value
            XCTAssertEqual(model.entryID, second.id)
            XCTAssertEqual(model.detail?.row.id, second.id)
            model.search(second.title)
            await waitForList(model)
            XCTAssertTrue(model.rows.contains { $0.id == second.id })
            model.search("")
            await waitForList(model)
            try await settle(window)
            XCTAssertEqual(model.detail?.row.id, second.id)
            XCTAssertEqual(table.selectedRow, 1)
            model.lock()
            try await settle(window)
            XCTAssertNil(model.info)
            XCTAssertFalse(descendants(host).contains { $0 is NSOutlineView })
            XCTAssertTrue(try Data(contentsOf: url) == original)
        }
    }
}
