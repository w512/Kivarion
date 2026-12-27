import AppKit
import SwiftUI

@MainActor
public final class NativeApplication: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuItemValidation {
    let model: VaultModel
    private(set) var window: NSWindow?
    private var observers: [(NotificationCenter, NSObjectProtocol)] = []
    private var monitor: Any?
    /// Covers the window while it is minimised, so the Dock shows no data.
    private var cover: NSView?
    private var quitting = false
    private(set) var licenses: NSWindow?

    /// Where Touch ID passwords are kept by this build, in words.
    public static var keychainStorage: String { KeychainBiometrics().storage }
    public static func keychainSelfTest() -> String { KeychainBiometrics.selfTest() }

    public override init() {
        model = VaultModel()
        super.init()
    }

    init(model: VaultModel) {
        self.model = model
        super.init()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        // Quick Look files left by a crash; another running copy keeps its own.
        model.preview.clearStale()
        NSApp.appearance = model.preferences.theme.appearance
        NSApp.mainMenu = makeMenu()
        model.selectLastFile()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1140, height: 730),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered, defer: false)
        window.title = "Kivarion"
        // Keep the title bar under AppKit control when SwiftUI switches to NavigationSplitView.
        let host = NSHostingView(rootView: NativeRoot(model: model))
        if let content = window.contentView {
            host.frame = content.bounds
            host.autoresizingMask = [.width, .height]
            content.addSubview(host)
        }
        window.contentMinSize = NSSize(width: 890, height: 540)
        window.isReleasedWhenClosed = false
        // No window state with paths or selection is written to disk.
        window.isRestorable = false
        window.delegate = self
        window.center()
        self.window = window
        watchSystem()
        show()
        startUpdates()
    }

    private func watchSystem() {
        monitor = NSEvent.addLocalMonitorForEvents(matching: [
            .keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel, .mouseMoved,
        ]) { [weak self] event in
            self?.model.activity()
            return event
        }
        let app = NotificationCenter.default
        let workspace = NSWorkspace.shared.notificationCenter
        let distributed = DistributedNotificationCenter.default()
        func on(
            _ center: NotificationCenter, _ name: Notification.Name, _ action: @escaping (VaultModel) -> Void
        ) {
            let token = center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated {
                    if let model = self?.model { action(model) }
                }
            }
            observers.append((center, token))
        }
        on(app, NSApplication.didResignActiveNotification) { $0.focusLost() }
        on(app, NSApplication.didBecomeActiveNotification) { $0.focusReturned() }
        for name in [
            NSWorkspace.willSleepNotification, NSWorkspace.screensDidSleepNotification,
            NSWorkspace.sessionDidResignActiveNotification,
        ] {
            on(workspace, name) { $0.systemLocked() }
        }
        for name in ["com.apple.screenIsLocked", "com.apple.screensaver.didstart"] {
            on(distributed, Notification.Name(name)) { $0.systemLocked() }
        }
    }

    func stopWatching() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        for (center, token) in observers { center.removeObserver(token) }
        observers = []
    }

    @objc func show() {
        if window?.isMiniaturized == true { window?.deminiaturize(nil) }
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    /// Closing hides the window once the queue is written; the database
    /// stays unlocked, as in Kivarion 1.8. The unlock form is cleared.
    public func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard !dialogActive else { return false }
        model.requestExit(.close) { ok in
            if ok { sender.orderOut(nil) }
        }
        return false
    }

    public func windowWillMiniaturize(_ notification: Notification) {
        model.conceal()
        if let window, let content = window.contentView, cover == nil {
            let view = NSVisualEffectView(frame: content.bounds)
            view.autoresizingMask = [.width, .height]
            view.material = .windowBackground
            view.state = .active
            let icon = NSImageView(image: NSApp.applicationIconImage)
            icon.frame = NSRect(
                x: (content.bounds.width - 96) / 2, y: (content.bounds.height - 96) / 2, width: 96, height: 96)
            icon.autoresizingMask = [.minXMargin, .maxXMargin, .minYMargin, .maxYMargin]
            view.addSubview(icon)
            content.addSubview(view)
            cover = view
            // Drawn now: the Dock takes its picture before the next update.
            window.displayIfNeeded()
        }
        if model.preferences.lockOnFocusLoss {
            model.autoLock("The database was locked when the window was minimised.")
        }
    }

    public func windowDidDeminiaturize(_ notification: Notification) {
        cover?.removeFromSuperview()
        cover = nil
    }

    var covered: Bool { cover != nil }
    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        show()
        return false
    }

    /// Waits for the queue; when it cannot be written, asks once whether to
    /// save a copy, stay, or quit and lose the changes.
    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !dialogActive else { return .terminateCancel }
        if model.dirty || model.draft != nil { show() }
        var answer: Bool?
        var waiting = false
        model.requestExit(.quit) { ok in
            if waiting { sender.reply(toApplicationShouldTerminate: ok) } else { answer = ok }
        }
        if let answer { return answer ? .terminateNow : .terminateCancel }
        waiting = true
        return .terminateLater
    }

    public func applicationWillTerminate(_ notification: Notification) {
        stopWatching()
        model.lock()
    }

    @objc private func quitApplication() { NSApp.terminate(nil) }
    /// The licenses and About windows close on their own; the main window
    /// waits for the queue.
    @objc private func closeWindow() { (auxiliary(NSApp.keyWindow) ?? window)?.performClose(nil) }
    func auxiliary(_ key: NSWindow?) -> NSWindow? {
        guard let key, key !== window, key.sheetParent == nil,
            key.styleMask.contains(.closable), NSApp.modalWindow == nil
        else { return nil }
        return key
    }

    @objc private func about() {
        NSApp.orderFrontStandardAboutPanel(options: [.credits: AboutText.credits])
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc func showLicenses() {
        if licenses == nil {
            let panel = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 880, height: 560),
                styleMask: [.titled, .closable, .miniaturizable, .resizable],
                backing: .buffered, defer: false)
            panel.title = "Open Source Licenses"
            panel.contentView = NSHostingView(rootView: LicensesView(components: Component.bundled()))
            panel.contentMinSize = NSSize(width: 600, height: 320)
            panel.isReleasedWhenClosed = false
            panel.isRestorable = false
            panel.center()
            licenses = panel
        }
        licenses?.makeKeyAndOrderFront(nil)
    }
    @objc private func openFile() {
        show()
        model.chooseFile()
    }
    @objc private func lock() {
        show()
        model.requestLock()
    }
    @objc private func saveCopy() {
        show()
        model.chooseCopy()
    }
    @objc private func settings() {
        show()
        model.settings()
    }
    @objc private func newEntry() {
        show()
        model.beginEntry()
    }
    @objc private func find() { model.focusSearch += 1 }
    @objc private func copyUserName() { model.copyField("UserName") }
    @objc private func copyPassword() { model.copyField("Password") }
    @objc private func restoreBackup() {
        show()
        if model.resolveDraft() { model.showRestore = true }
    }
    @objc private func changeKey() {
        show()
        if model.resolveDraft(), model.allowEditing() { model.showKeyChange = true }
    }

    var dialogActive: Bool {
        model.showSettings || model.showRestore || model.showKeyChange || model.creating || model.showHistory
            || model.showGenerator || model.showIconPicker || model.interactions > 0 || model.resetting
            || window?.attachedSheet != nil || NSApp?.modalWindow != nil
    }
    private var composing: Bool {
        (window?.firstResponder as? NSTextView)?.hasMarkedText() == true
    }

    public func validateMenuItem(_ item: NSMenuItem) -> Bool {
        if item.action == #selector(about) || item.action == #selector(showLicenses) {
            return NSApp.modalWindow == nil
        }
        if item.action == #selector(closeWindow), auxiliary(NSApp.keyWindow) != nil { return true }
        if dialogActive || composing || model.saving || model.busy != nil || model.covered
            || model.working != nil
        {
            return false
        }
        if item.action == #selector(checkForUpdates) { return model.updates != nil && !model.opening }
        if item.action == #selector(copyUserName) || item.action == #selector(copyPassword) {
            return model.detail != nil && model.draft == nil
        }
        if item.action == #selector(restoreBackup) { return model.status?.autosave == true && model.editable }
        if item.action == #selector(changeKey) { return model.editable }
        if item.action == #selector(settings) { return !model.opening }
        if item.action == #selector(saveCopy) { return model.info?.canCopy == true }
        if item.action == #selector(newEntry) {
            return model.editable && !model.inside(model.parentID) && !model.loading
        }
        if item.action == #selector(openFile) { return model.info == nil && !model.opening }
        if item.action == #selector(find) || item.action == #selector(lock) { return model.info != nil }
        return true
    }

    private func makeMenu() -> NSMenu {
        let bar = NSMenu()
        func menu(_ title: String) -> NSMenu {
            let item = bar.addItem(withTitle: title, action: nil, keyEquivalent: "")
            let sub = NSMenu(title: title)
            item.submenu = sub
            return sub
        }
        let app = menu("Kivarion")
        app.addItem(
            withTitle: "About Kivarion",
            action: #selector(about), keyEquivalent: ""
        ).target = self
        app.addItem(
            withTitle: "Check for Updates…", action: #selector(checkForUpdates), keyEquivalent: ""
        ).target = self
        app.addItem(
            withTitle: "Open Source Licenses…", action: #selector(showLicenses), keyEquivalent: ""
        ).target = self
        app.addItem(.separator())
        app.addItem(
            withTitle: "Hide Kivarion", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        app.addItem(
            withTitle: "Quit Kivarion", action: #selector(quitApplication),
            keyEquivalent: "q"
        ).target = self
        app.insertItem(withTitle: "Settings…", action: #selector(settings), keyEquivalent: ",", at: 1)
            .target = self
        let file = menu("File")
        file.addItem(withTitle: "New Entry", action: #selector(newEntry), keyEquivalent: "n").target = self
        file.addItem(withTitle: "Save Copy…", action: #selector(saveCopy), keyEquivalent: "s").target = self
        file.addItem(withTitle: "Open Database…", action: #selector(openFile), keyEquivalent: "o").target =
            self
        file.addItem(.separator())
        file.addItem(withTitle: "Restore Backup…", action: #selector(restoreBackup), keyEquivalent: "").target =
            self
        file.addItem(withTitle: "Change Master Key…", action: #selector(changeKey), keyEquivalent: "").target =
            self
        file.addItem(.separator())
        file.addItem(withTitle: "Lock Database", action: #selector(lock), keyEquivalent: "l").target = self
        file.addItem(
            withTitle: "Close Window", action: #selector(closeWindow), keyEquivalent: "w"
        ).target = self
        let edit = menu("Edit")
        for (title, action, key) in [
            ("Undo", "undo:", "z"), ("Redo", "redo:", "Z"), ("Cut", "cut:", "x"),
            ("Copy", "copy:", "c"), ("Paste", "paste:", "v"), ("Select All", "selectAll:", "a"),
        ] {
            edit.addItem(withTitle: title, action: NSSelectorFromString(action), keyEquivalent: key)
        }
        edit.addItem(.separator())
        edit.addItem(withTitle: "Find", action: #selector(find), keyEquivalent: "f").target = self
        edit.addItem(.separator())
        edit.addItem(withTitle: "Copy Username", action: #selector(copyUserName), keyEquivalent: "b").target =
            self
        edit.addItem(withTitle: "Copy Password", action: #selector(copyPassword), keyEquivalent: "C").target =
            self
        let windows = menu("Window")
        windows.addItem(
            withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        windows.addItem(withTitle: "Show Kivarion", action: #selector(show), keyEquivalent: "").target = self
        NSApp.windowsMenu = windows
        return bar
    }
}
