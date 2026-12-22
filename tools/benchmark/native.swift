import AppKit
import SwiftUI

@main @MainActor
struct NativeRun {
    static func now() -> Double { Date().timeIntervalSince1970 * 1000 }
    static func emit(_ line: String) {
        print("BENCH " + line)
        fflush(stdout)
    }
    static func table(_ view: NSView) -> NSTableView? {
        if let result = view as? NSTableView, !(result is NSOutlineView) { return result }
        for sub in view.subviews { if let result = table(sub) { return result } }
        return nil
    }
    static func rendered(_ window: NSWindow, rows: Int) async throws {
        for _ in 0..<500 {
            window.displayIfNeeded()
            if let table = table(window.contentView!), table.numberOfRows == rows,
                table.view(atColumn: 0, row: 0, makeIfNecessary: false) != nil
            {
                return
            }
            try await Task.sleep(nanoseconds: 1_000_000)
        }
        throw VaultError.Invalid
    }
    static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        let suite = "app.kivarion.benchmark." + UUID().uuidString
        let prefs = Preferences(defaults: UserDefaults(suiteName: suite)!)
        let model = VaultModel(preferences: prefs)
        let delegate = NativeApplication(model: model)
        app.delegate = delegate
        Task { @MainActor in
            do {
                while delegate.window == nil { try await Task.sleep(nanoseconds: 1_000_000) }
                let window = delegate.window!
                window.displayIfNeeded()
                let ready = now()
                let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
                defer { try? FileManager.default.removeItem(at: dir) }
                let path = dir.appendingPathComponent("bench.kdbx")
                try FileManager.default.copyItem(
                    at: URL(fileURLWithPath: "target/benchmark-input.kdbx"), to: path)
                var cycles = [[Double]]()
                for i in 0..<3 {
                    let start = now()
                    model.selectFile(path)
                    model.password = "123"
                    model.unlock()
                    await model.openTask?.value
                    let opened = now()
                    await model.listTask?.value
                    try await rendered(window, rows: 5000)
                    let first = now()
                    emit("open")
                    guard let reader = model.session, model.rows.count == 5000,
                        table(window.contentView!)?.numberOfRows == 5000
                    else { throw VaultError.Invalid }
                    await model.detailTask?.value
                    let cardStart = now()
                    model.selectEntry(model.rows[1].id)
                    await model.detailTask?.value
                    try await Task.sleep(nanoseconds: 1_000_000)
                    window.displayIfNeeded()
                    guard model.detail?.row.id == model.rows[1].id else { throw VaultError.Invalid }
                    let card = now() - cardStart
                    let searchStart = now()
                    model.search("Test 4999")
                    await model.listTask?.value
                    try await rendered(window, rows: 1)
                    let search = now() - searchStart
                    guard model.rows.count == 1, let row = model.rows.first, row.title == "Test 4999" else {
                        throw VaultError.Invalid
                    }
                    await model.detailTask?.value
                    let saveStart = now()
                    _ = try reader.saveEntry(id: row.id, parent: row.groupId, fields: ["Notes": "cycle \(i)"])
                    let state = try await Task.detached { try reader.flush() }.value
                    guard state.problem == nil, state.saved == state.revision else { throw VaultError.Invalid }
                    cycles.append([opened - start, first - opened, card, search, now() - saveStart])
                    emit("cycle")
                    model.lock()
                    window.displayIfNeeded()
                    try await Task.sleep(nanoseconds: 20_000_000)
                }
                let result = try JSONSerialization.data(withJSONObject: ["ready": ready, "cycles": cycles])
                emit(String(decoding: result, as: UTF8.self))
            } catch { emit("failed") }
            prefs.defaults.removePersistentDomain(forName: suite)
            app.terminate(nil)
        }
        withExtendedLifetime(delegate) { app.run() }
    }
}
