import AppKit
import SwiftUI
import XCTest

@testable import KivarionNative

@MainActor
final class SettingsTests: XCTestCase {
    let suite = "app.kivarion.settings.tests." + UUID().uuidString
    var folder: URL!
    var prefs: Preferences!
    var model: VaultModel!
    var bio: FakeBiometrics!
    var originalAppearance: NSAppearance?
    override func setUp() async throws {
        originalAppearance = NSApplication.shared.appearance
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        prefs = Preferences(defaults: UserDefaults(suiteName: suite)!, recoveryFolder: folder)
        bio = FakeBiometrics()
        model = VaultModel(preferences: prefs, biometrics: bio)
    }
    override func tearDown() async throws {
        model.lock()
        prefs.defaults.removePersistentDomain(forName: suite)
        NSApp.appearance = originalAppearance
        try FileManager.default.removeItem(at: folder)
    }
    private func settle() async throws {
        await model.listTask?.value
        await model.detailTask?.value
        try await Task.sleep(nanoseconds: 180_000_000)
    }
    func testCleanupAndBounds() async throws {
        let path = folder.appendingPathComponent("vault.kdbx")
        let key = folder.appendingPathComponent("key")
        let bytes = Data([1, 4, 5])
        try bytes.write(to: path)
        try bytes.write(to: key)
        prefs.defaults.set("untouched", forKey: "other")
        prefs.notices = [RecoveryNotice(vault: path.path, recovery: nil, date: Date(), reason: "test")]
        prefs.setTouchID(true, for: path)
        prefs.setKeyFile(key, for: path)
        prefs.setCollapsed(["id"], for: path)
        bio.secrets = [path.path: "dummy"]
        model.selectFile(path)
        XCTAssertTrue(model.touchIDEnabled)
        XCTAssertEqual(model.keyFile, key)
        prefs.backupDepth = 99
        XCTAssertEqual(prefs.backupDepth, 20)
        prefs.backupDepth = 0
        XCTAssertEqual(prefs.backupDepth, 1)
        prefs.theme = .dark
        model.order = EntryOrder(field: .modified, descending: true)
        XCTAssertEqual(prefs.order.field, .modified)
        prefs.resize(.entries, to: 382)
        prefs.resize(.entries, to: 0)
        XCTAssertEqual(prefs.width(.entries), 382)
        let removed = await model.forgetSavedData(reset: false)
        XCTAssertTrue(removed)
        XCTAssertTrue(bio.secrets.isEmpty && !model.touchIDEnabled && prefs.collapsed(path).isEmpty)
        XCTAssertNil(model.keyFile)
        XCTAssertNil(prefs.keyFile(for: path))
        XCTAssertEqual(prefs.theme, .dark)
        XCTAssertEqual(NSApp.appearance?.name, .darkAqua)
        _ = await model.forgetSavedData(reset: true)
        XCTAssertNil(NSApp.appearance)
        XCTAssertEqual(prefs.backupDepth, 3)
        XCTAssertEqual(prefs.width(.entries), 300)
        XCTAssertEqual(model.order, EntryOrder())
        XCTAssertEqual(prefs.defaults.string(forKey: "other"), "untouched")
        XCTAssertEqual(prefs.notices.count, 1)
        XCTAssertEqual(try Data(contentsOf: path), bytes)
        XCTAssertEqual(try Data(contentsOf: key), bytes)
    }

    func testDepthChangesInOpenSession() async throws {
        let file = folder.appendingPathComponent("test.kdbx")
        model.create("Test", password: "123")
        await model.listTask?.value
        prefs.backupDepth = 2
        model.saveCopy(file)
        await model.copyTask?.value
        let reader = try XCTUnwrap(model.session)
        let root = try XCTUnwrap(model.groups.first?.id)
        for i in 1...4 {
            if i == 4 {
                prefs.backupDepth = 1
                model.preferencesChanged()
            }
            _ = try reader.saveGroup(id: nil, parent: root, name: "test \(i)")
            let status = try await Task.detached { try reader.flush() }.value
            XCTAssertNil(status.problem)
            XCTAssertEqual(try reader.backups().count, i == 4 ? 1 : min(i, 2))
        }
    }

    private final class FakeUpdates: Updates {
        var automatic = false
        var checks = 0
        func check() { checks += 1 }
    }

    func testUpdatesWaitForTheVault() async throws {
        let previous = NSApp.mainMenu
        let windows = NSApp.windowsMenu
        let delegate = NativeApplication(model: model)
        defer {
            delegate.stopWatching()
            delegate.window?.orderOut(nil)
            NSApp.mainMenu = previous
            NSApp.windowsMenu = windows
        }
        delegate.applicationDidFinishLaunching(Notification(name: NSApplication.didFinishLaunchingNotification))
        let item = try XCTUnwrap(
            NSApp.mainMenu?.items.first?.submenu?.items.first { $0.title == "Check for Updates…" })
        // Sparkle is only in the packaged app.
        XCTAssertNil(model.updates)
        XCTAssertFalse(delegate.validateMenuItem(item))
        let updates = FakeUpdates()
        model.updates = updates
        XCTAssertTrue(delegate.validateMenuItem(item))
        XCTAssertTrue(NSApp.sendAction(item.action!, to: item.target, from: item))
        XCTAssertEqual(updates.checks, 1)

        func install() async -> Bool {
            await withCheckedContinuation { next in delegate.quitForUpdate { next.resume(returning: $0) } }
        }
        // Changes that are in no file: staying cancels the update.
        let file = folder.appendingPathComponent("vault.kdbx")
        model.create("Vault", password: "123")
        try await settle()
        model.exitDecision = { .cancel }
        let cancelled = await install()
        XCTAssertFalse(cancelled)
        XCTAssertNotNil(model.info)
        XCTAssertFalse(model.covered)

        // An open dialog is never closed behind the person's back.
        model.exitDecision = { XCTFail("no exit question expected"); return .cancel }
        model.showSettings = true
        let blocked = await install()
        XCTAssertFalse(blocked)
        XCTAssertNotNil(model.error)
        model.showSettings = false

        // A change still in the queue is in the file before the update goes on.
        model.saveCopy(file)
        await model.copyTask?.value
        let root = try XCTUnwrap(model.groups.first?.id)
        _ = try model.session?.saveEntry(id: nil, parent: root, fields: ["Title": "Last change"])
        model.changed(group: root)
        let accepted = await install()
        XCTAssertTrue(accepted)
        XCTAssertNil(model.info)
        model.selectFile(file)
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        await model.listTask?.value
        XCTAssertEqual(model.rows.map(\.title), ["Last change"])
        model.lock()

        updates.automatic = true
        _ = await model.forgetSavedData(reset: false)
        XCTAssertTrue(updates.automatic)
        _ = await model.forgetSavedData(reset: true)
        XCTAssertFalse(updates.automatic)
    }

    func testLastDatabaseIsOfferedAtTheNextStart() async throws {
        let previous = NSApp.mainMenu
        let windows = NSApp.windowsMenu
        defer {
            NSApp.mainMenu = previous
            NSApp.windowsMenu = windows
        }
        /// The file the unlock form shows after a start with these settings.
        func start() -> VaultModel {
            let next = VaultModel(preferences: prefs, biometrics: bio)
            let delegate = NativeApplication(model: next)
            delegate.applicationDidFinishLaunching(
                Notification(name: NSApplication.didFinishLaunchingNotification))
            delegate.stopWatching()
            delegate.window?.orderOut(nil)
            return next
        }
        let first = folder.appendingPathComponent("first.kdbx")
        let second = folder.appendingPathComponent("second.kdbx")
        XCTAssertNil(start().file)

        // A new database counts once it has a file.
        model.create("First", password: "123")
        XCTAssertNil(prefs.lastDatabase)
        model.saveCopy(first)
        await model.copyTask?.value
        model.lock()
        XCTAssertEqual(prefs.lastDatabase?.path, first.path)
        try FileManager.default.copyItem(at: first, to: second)

        // Choosing a file or a wrong password does not count, opening does.
        model.selectFile(second)
        model.password = "wrong"
        model.unlock()
        await model.openTask?.value
        XCTAssertNil(model.info)
        XCTAssertEqual(prefs.lastDatabase?.path, first.path)
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        XCTAssertNotNil(model.info)
        model.lock()

        // Offered, still locked and without a password.
        let next = start()
        XCTAssertEqual(next.file?.path, second.path)
        XCTAssertNil(next.info)
        XCTAssertFalse(next.opening)
        XCTAssertTrue(next.password.isEmpty)

        // A missing file is not offered, but comes back with its disk.
        let away = folder.appendingPathComponent("away.kdbx")
        try FileManager.default.moveItem(at: second, to: away)
        XCTAssertNil(start().file)
        try FileManager.default.moveItem(at: away, to: second)
        XCTAssertEqual(start().file?.path, second.path)

        let forgotten = await model.forgetSavedData(reset: false)
        XCTAssertTrue(forgotten)
        XCTAssertNil(start().file)
    }

    func testMenusAndMarkedText() async throws {
        let previous = NSApp.mainMenu
        let windows = NSApp.windowsMenu
        let delegate = NativeApplication(model: model)
        defer {
            delegate.stopWatching()
            delegate.window?.orderOut(nil)
            NSApp.mainMenu = previous
            NSApp.windowsMenu = windows
        }
        delegate.applicationDidFinishLaunching(Notification(name: NSApplication.didFinishLaunchingNotification))
        model.create("Example", password: "123")
        try await settle()
        let items = NSApp.mainMenu!.items.flatMap { $0.submenu?.items ?? [] }
        let quit = try XCTUnwrap(items.first { $0.keyEquivalent == "q" })
        let new = try XCTUnwrap(items.first { $0.keyEquivalent == "n" })
        let find = try XCTUnwrap(items.first { $0.keyEquivalent == "f" })
        XCTAssertTrue(delegate.validateMenuItem(new))
        XCTAssertTrue(NSApp.sendAction(find.action!, to: find.target, from: find))
        try await settle()
        XCTAssertEqual(model.focusSearch, 1)
        let editor = try XCTUnwrap(delegate.window?.firstResponder as? NSTextView)
        editor.setMarkedText(
            "に", selectedRange: NSRange(location: 1, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertFalse(delegate.validateMenuItem(new))
        editor.unmarkText()
        try await settle()
        for key in [
            \VaultModel.showSettings, \.showHistory, \.showIconPicker, \.showGenerator, \.showKeyChange,
            \.showRestore, \.creating,
        ] {
            model[keyPath: key] = true
            XCTAssertFalse(delegate.validateMenuItem(new))
            XCTAssertFalse(delegate.validateMenuItem(find))
            XCTAssertFalse(delegate.validateMenuItem(quit))
            XCTAssertEqual(delegate.applicationShouldTerminate(NSApp), .terminateCancel)
            model[keyPath: key] = false
        }
        XCTAssertTrue(delegate.validateMenuItem(new))
        XCTAssertTrue(NSApp.sendAction(new.action!, to: new.target, from: new))
        XCTAssertNotNil(model.draft)
        let escape = try XCTUnwrap(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: delegate.window!.windowNumber, context: nil, characters: "\u{1b}",
                charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
        try await settle()
        NSApp.sendEvent(escape)
        try await settle()
        XCTAssertNil(model.draft)
        XCTAssertTrue(delegate.validateMenuItem(quit))
    }

    func testSettingsSheet() async throws {
        let view = NSHostingView(rootView: SettingsView(model: model))
        view.appearance = NSAppearance(named: .aqua)
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: view.fittingSize), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = view
        window.orderBack(nil)
        try await settle()
        XCTAssertLessThan(view.bounds.height, 690)
        if let path = ProcessInfo.processInfo.environment["NATIVE_TEST_SETTINGS"] {
            let bitmap = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
        }
    }

    func testLayoutAndThemes() async throws {
        let source = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent(
            "../../../fixtures/SwiftLarge.kdbx"
        ).standardizedFileURL
        let path = folder.appendingPathComponent("large.kdbx")
        try FileManager.default.copyItem(at: source, to: path)
        prefs.resize(.groups, to: 266)
        prefs.resize(.entries, to: 344)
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
        func tables(_ view: NSView) -> [NSTableView] {
            if let table = view as? NSTableView { return [table] }
            return view.subviews.flatMap(tables)
        }
        for theme in [Preferences.Theme.light, .dark] {
            prefs.theme = theme
            model.preferencesChanged()
            model.selectFile(path)
            model.password = "123"
            model.unlock()
            await model.openTask?.value
            try await settle()
            window.displayIfNeeded()
            XCTAssertEqual(
                window.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]),
                theme == .dark ? .darkAqua : .aqua)
            let tree = try XCTUnwrap(tables(host).compactMap { $0 as? NSOutlineView }.first)
            let list = try XCTUnwrap(tables(host).first { !($0 is NSOutlineView) })
            XCTAssertEqual(tree.accessibilityLabel(), "Groups")
            XCTAssertEqual(list.accessibilityLabel(), "Entries")
            XCTAssertEqual(tree.enclosingScrollView!.frame.width, 266, accuracy: 3)
            XCTAssertEqual(list.enclosingScrollView!.frame.width, 344, accuracy: 3)
            let root = try XCTUnwrap(tree.item(atRow: 1))
            if theme == .light {
                tree.collapseItem(root)
                XCTAssertEqual(prefs.collapsed(path), Set([model.groups[0].id]))
            } else {
                XCTAssertFalse(tree.isItemExpanded(root))
                tree.expandItem(root)
                XCTAssertTrue(prefs.collapsed(path).isEmpty)
            }
            model.lock()
            try await settle()
        }
    }
}
