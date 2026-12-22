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

    func testTypedPasswordCanBeShownAndHidesByItself() async throws {
        let app = NSApplication.shared
        let model = VaultModel()
        model.selectFile(fixture("Kivarion-1.8.1"))
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 620), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingView(rootView: NativeRoot(model: model))
        window.contentView = host
        defer { window.close() }
        app.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
        try await settle(window)
        func field() throws -> NSTextField {
            try XCTUnwrap(descendants(host).compactMap { $0 as? NSTextField }.first { $0.isEditable })
        }
        model.password = "typed"
        try await settle(window)
        XCTAssertTrue(try field() is NSSecureTextField)
        model.toggleSecret("unlock")
        try await settle(window)
        XCTAssertFalse(try field() is NSSecureTextField)
        XCTAssertEqual(try field().stringValue, "typed")
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_UNLOCK"] {
            let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
        }
        // The caret is after the text, so typing continues the password.
        func caret() -> NSRange? { (window.firstResponder as? NSTextView)?.selectedRange() }
        XCTAssertEqual(caret(), NSRange(location: 5, length: 0))
        // Leaving the app or minimising the window hides it, the text stays.
        model.conceal()
        try await settle(window)
        XCTAssertTrue(try field() is NSSecureTextField)
        XCTAssertEqual(caret(), NSRange(location: 5, length: 0))
        XCTAssertEqual(model.password, "typed")
        model.toggleSecret("unlock")
        model.unlock()
        XCTAssertTrue(model.shownSecrets.isEmpty)
        model.toggleSecret("unlock")
        XCTAssertTrue(model.shownSecrets.isEmpty)
        await model.openTask?.value
        XCTAssertNotNil(model.error)
        model.toggleSecret("unlock")
        model.selectFile(fixture("TestDatabase"))
        XCTAssertTrue(model.shownSecrets.isEmpty)
        XCTAssertTrue(model.password.isEmpty)
    }

    func testPasswordFieldsInDialogsAndTheEditor() async throws {
        _ = NSApplication.shared
        let model = VaultModel()
        func host<V: View>(_ view: V, _ name: String) throws -> (NSWindow, () -> [NSTextField], () throws -> Void) {
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 520, height: 560), styleMask: [.titled],
                backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            let host = NSHostingView(rootView: view)
            window.contentView = host
            window.orderFront(nil)
            let fields = { self.descendants(host).compactMap { $0 as? NSTextField }.filter(\.isEditable) }
            return (window, fields, {
                guard let folder = ProcessInfo.processInfo.environment["NATIVE_TEST_SECRETS"] else { return }
                let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bitmap)
                try bitmap.representation(using: .png, properties: [:])?
                    .write(to: URL(fileURLWithPath: folder + "/secret-\(name).png"))
            })
        }
        func secure(_ fields: [NSTextField]) -> Int { fields.filter { $0 is NSSecureTextField }.count }

        // One button shows the password and its confirmation. The focus stays
        // in the field that had it.
        let (create, createFields, shootCreate) = try host(NewVaultView(model: model), "new")
        try await settle(create)
        XCTAssertEqual(secure(createFields()), 2)
        create.makeFirstResponder(createFields().last)
        create.firstResponder?.tryToPerform(#selector(NSResponder.insertText(_:)), with: "typed")
        try await settle(create)
        model.toggleSecret("new")
        try await settle(create)
        XCTAssertEqual(secure(createFields()), 0)
        XCTAssertEqual(createFields().last?.stringValue, "typed")
        XCTAssertTrue(createFields().last?.currentEditor() === create.firstResponder)
        XCTAssertEqual(
            (create.firstResponder as? NSTextView)?.selectedRange(), NSRange(location: 5, length: 0))
        try shootCreate()
        model.conceal()
        try await settle(create)
        XCTAssertEqual(secure(createFields()), 2)
        model.toggleSecret("new")
        create.contentView = NSView()
        try await settle(create)
        XCTAssertTrue(model.shownSecrets.isEmpty)
        create.close()

        // The current and the new password are shown separately.
        let (change, changeFields, shootChange) = try host(KeyChangeView(model: model), "key")
        try await settle(change)
        XCTAssertEqual(secure(changeFields()), 3)
        model.toggleSecret("key.new")
        try await settle(change)
        XCTAssertEqual(secure(changeFields()), 1)
        try shootChange()
        change.close()

        model.create("New", password: "123")
        await waitForList(model)
        model.beginCard()
        let (editor, editorFields, shootEditor) = try host(EditorView(model: model), "editor")
        try await settle(editor)
        let hidden = secure(editorFields())
        XCTAssertGreaterThan(hidden, 1)
        model.toggleSecret("edit.PIN")
        try await settle(editor)
        XCTAssertEqual(secure(editorFields()), hidden - 1)
        try shootEditor()
        // The next draft starts with everything hidden.
        model.draftDecision = { .discard }
        model.beginCard()
        try await settle(editor)
        XCTAssertEqual(secure(editorFields()), hidden)
        editor.close()
        model.draft = nil
        model.lock()
    }

    func testListColumnsFillTheirWidth() async throws {
        _ = NSApplication.shared
        for width in [1140.0, 1500.0] {
            let model = VaultModel()
            model.create("Widths", password: "123")
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: width, height: 700), styleMask: [.titled, .resizable],
                backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            defer { window.close() }
            let host = NSHostingView(rootView: NativeRoot(model: model))
            window.contentView = host
            window.orderFront(nil)
            let root = try XCTUnwrap(model.groups.first?.id)
            for index in 0..<30 {
                _ = try model.session?.updateEntry(
                    id: nil, parent: root,
                    changes: EntryDraft(
                        id: nil, parent: root, original: [:], masked: [], fields: ["Title": "Entry \(index)"]
                    ).entryChanges)
            }
            model.changed(group: root)
            await waitForList(model)
            // No forced layout here: it hides a column left at its first width.
            func check(_ step: String) async throws {
                try await Task.sleep(nanoseconds: 300_000_000)
                let tables = descendants(host).compactMap { $0 as? NSTableView }
                XCTAssertEqual(tables.count, 2, step)
                for table in tables {
                    let gap = table.bounds.width - table.tableColumns[0].width
                    XCTAssertTrue((0...45).contains(gap), "\(step): \(type(of: table)) leaves \(gap)")
                }
            }
            try await check("opened")
            window.setContentSize(NSSize(width: width + 200, height: 700))
            try await check("resized")
            model.lock()
        }
    }

    /// The first click in an inactive window only activates it, and tests may
    /// run behind other apps.
    private final class ActiveWindow: NSWindow {
        override var isKeyWindow: Bool { true }
    }

    func testClicksClearTheSelection() async throws {
        _ = NSApplication.shared
        let model = VaultModel()
        model.create("Clicks", password: "123")
        let root = try XCTUnwrap(model.groups.first?.id)
        for title in ["One", "Two"] {
            _ = try model.session?.saveEntry(id: nil, parent: root, fields: ["Title": title])
        }
        model.changed(group: root)
        await waitForList(model)
        let window = ActiveWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1140, height: 700), styleMask: [.titled, .resizable],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let host = NSHostingView(rootView: NativeRoot(model: model))
        window.contentView = host
        window.orderFront(nil)
        try await settle(window)
        let table = try XCTUnwrap(
            descendants(host).compactMap { $0 as? NSTableView }.first { !($0 is NSOutlineView) })
        func click(_ point: NSPoint, _ flags: NSEvent.ModifierFlags = []) throws {
            let place = table.convert(point, to: nil)
            let events = try [NSEvent.EventType.leftMouseDown, .leftMouseUp].map {
                try XCTUnwrap(
                    NSEvent.mouseEvent(
                        with: $0, location: place, modifierFlags: flags,
                        timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                        context: nil, eventNumber: 1, clickCount: 1, pressure: 1))
            }
            // The table waits for the release while it handles the press.
            NSApp.postEvent(events[1], atStart: true)
            table.mouseDown(with: events[0])
        }
        let row = NSPoint(x: 100, y: table.rect(ofRow: 1).midY)
        let below = NSPoint(x: 100, y: table.rect(ofRow: 1).maxY + 60)
        XCTAssertTrue(table.bounds.contains(below))
        XCTAssertNil(model.entryID)
        for (point, flags) in [(below, NSEvent.ModifierFlags()), (row, .command)] {
            try click(row)
            XCTAssertEqual(model.entryID, model.rows[1].id)
            await model.detailTask?.value
            try click(point, flags)
            XCTAssertNil(model.entryID)
            XCTAssertNil(model.detail)
        }

        // An unsaved draft that is kept keeps its entry selected.
        try click(row)
        await model.detailTask?.value
        model.beginEntry(model.detail)
        model.draft?.fields["Title"] = "Unsaved"
        model.draftDecision = { .keep }
        table.deselectAll(nil)
        XCTAssertEqual(model.entryID, model.rows[1].id)
        XCTAssertEqual(table.selectedRow, 1)
        model.draftDecision = { .discard }
        table.deselectAll(nil)
        XCTAssertNil(model.draft)
        XCTAssertNil(model.entryID)
        model.lock()
    }

    func testOnlyANewDatabaseHasASaveButton() async throws {
        _ = NSApplication.shared
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let model = VaultModel()
        model.create("New", password: "123")
        await waitForList(model)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1140, height: 500), styleMask: [.titled, .resizable],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let host = NSHostingView(rootView: NativeRoot(model: model))
        window.contentView = host
        window.orderFront(nil)
        // SwiftUI draws the titles itself, so the buttons are counted.
        func toolbarButtons() async throws -> Int {
            try await settle(window)
            return descendants(host).filter {
                guard $0 is NSButton else { return false }
                let frame = $0.convert($0.bounds, to: host)
                return (host.isFlipped ? frame.midY : host.bounds.height - frame.midY) < 54
            }.count
        }
        // Save… and Lock.
        let new = try await toolbarButtons()
        XCTAssertEqual(new, 2)
        if let folder = ProcessInfo.processInfo.environment["NATIVE_TEST_SECRETS"] {
            let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?
                .write(to: URL(fileURLWithPath: folder + "/save-button.png"))
        }
        model.saveCopy(folder.appendingPathComponent("new.kdbx"))
        await model.copyTask?.value
        let saved = try await toolbarButtons()
        XCTAssertEqual(saved, 1)
        model.lock()
        // KDBX 4.0 offers its copy when the first change starts.
        model.selectFile(fixture("TestDatabase"))
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        let old = try await toolbarButtons()
        XCTAssertEqual(model.info?.canConvert, true)
        XCTAssertEqual(old, 1)
        model.lock()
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
        XCTAssertNil(model.detail)
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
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
            XCTAssertFalse(model.rows.isEmpty)
            XCTAssertNil(model.keyFile)
            model.lock()
        }
    }

    func testLargeSearchAndSelection() async throws {
        let model = try await open("SwiftLarge")
        XCTAssertEqual(model.rows.count, 5000)
        let first = try XCTUnwrap(model.rows.first)
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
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
        // A search opens its first result; a group does not.
        XCTAssertEqual(model.entryID, model.rows.first?.id)
        model.search("synthetic-4999")
        await waitForList(model)
        XCTAssertTrue(model.rows.isEmpty)
        model.search("Test 3")
        model.selectGroup(first.groupId)
        await waitForList(model)
        XCTAssertTrue(model.query.isEmpty)
        XCTAssertEqual(model.rows.count, 5000)
        XCTAssertNil(model.entryID)
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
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
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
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
            // Nothing is selected until the user picks a row.
            XCTAssertNil(model.entryID)
            XCTAssertEqual(table.selectedRow, -1)
            window.makeFirstResponder(table)
            table.keyDown(with: event)
            XCTAssertEqual(model.entryID, model.rows.first?.id)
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

            // Esc clears the selection.
            let escape = try XCTUnwrap(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: window.windowNumber, context: nil, characters: "\u{1b}",
                    charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
            table.keyDown(with: escape)
            XCTAssertNil(model.entryID)
            XCTAssertNil(model.detail)
            XCTAssertEqual(table.selectedRow, -1)
            model.lock()
            try await settle(window)
            XCTAssertNil(model.info)
            XCTAssertFalse(descendants(host).contains { $0 is NSOutlineView })
            XCTAssertTrue(try Data(contentsOf: url) == original)
        }
    }
}
