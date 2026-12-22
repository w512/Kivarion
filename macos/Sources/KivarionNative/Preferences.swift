import AppKit
import SQLite3

/// Settings of this client. Kivarion 1.8 shares the bundle identifier but kept
/// its settings in WebKit storage, so they are read only by an explicit import
/// and never removed. A reset deletes known keys, not the whole domain.
@MainActor
final class Preferences {
    static let limits = (autoLock: 0...1440, clipboard: 0...600)
    let defaults: UserDefaults
    /// Where encrypted recovery copies go when a lock cannot wait for a save.
    let recoveryFolder: URL

    init(defaults: UserDefaults = .standard, recoveryFolder: URL? = nil) {
        self.defaults = defaults
        self.recoveryFolder =
            recoveryFolder
            ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent(KeychainBiometrics.service, isDirectory: true)
            .appendingPathComponent("Recovery", isDirectory: true)
    }

    private func number(_ key: String, _ range: ClosedRange<Int>, _ fallback: Int) -> Int {
        guard defaults.object(forKey: key) != nil else { return fallback }
        return min(range.upperBound, max(range.lowerBound, defaults.integer(forKey: key)))
    }

    enum Theme: String, CaseIterable {
        case system, light, dark
        var appearance: NSAppearance? {
            switch self {
            case .system: return nil
            case .light: return NSAppearance(named: .aqua)
            case .dark: return NSAppearance(named: .darkAqua)
            }
        }
    }

    var theme: Theme {
        get { Theme(rawValue: defaults.string(forKey: "theme") ?? "") ?? .system }
        set { defaults.set(newValue.rawValue, forKey: "theme") }
    }
    var backupDepth: Int {
        get { number("backupDepth", 1...20, 3) }
        set { defaults.set(min(20, max(1, newValue)), forKey: "backupDepth") }
    }
    var counts: Bool {
        get { defaults.object(forKey: "showGroupCounts") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "showGroupCounts") }
    }
    var order: EntryOrder {
        get {
            EntryOrder(
                field: EntryOrder.Field(rawValue: defaults.string(forKey: "sort.field") ?? "") ?? .title,
                descending: defaults.bool(forKey: "sort.descending"))
        }
        set {
            defaults.set(newValue.field.rawValue, forKey: "sort.field")
            defaults.set(newValue.descending, forKey: "sort.descending")
        }
    }
    enum Column: String {
        case groups, entries
        var range: ClosedRange<Int> { self == .groups ? 170...420 : 215...520 }
        var initial: Int { self == .groups ? 225 : 300 }
    }
    func width(_ column: Column) -> CGFloat {
        CGFloat(number("width." + column.rawValue, column.range, column.initial))
    }
    func resize(_ column: Column, to value: CGFloat) {
        guard value.isFinite, CGFloat(column.range.lowerBound)...CGFloat(column.range.upperBound) ~= value,
            value.rounded() != width(column)
        else { return }
        defaults.set(Int(value.rounded()), forKey: "width." + column.rawValue)
    }

    func collapsed(_ url: URL?) -> Set<String> {
        guard let url else { return [] }
        return Set(defaults.stringArray(forKey: "collapsed:" + Self.account(url)) ?? [])
    }
    func setCollapsed(_ ids: Set<String>, for url: URL?) {
        guard let url else { return }
        let key = "collapsed:" + Self.account(url)
        if ids.isEmpty { defaults.removeObject(forKey: key) } else { defaults.set(ids.sorted(), forKey: key) }
    }
    func resetSettings() {
        let own: Set<String> = [
            "theme", "backupDepth", "showGroupCounts", "autoLockMinutes", "lockOnFocusLoss",
            "lockOnSystemLock", "clipboardSeconds", "downloadSiteIcons", "width.groups", "width.entries",
            "sort.field", "sort.descending",
        ]
        for key in defaults.dictionaryRepresentation().keys
        where own.contains(key) || key.hasPrefix("generator.") || key.hasPrefix("collapsed:") {
            defaults.removeObject(forKey: key)
        }
    }

    /// Minutes without activity in the app; 0 turns the timer off.
    var autoLockMinutes: Int {
        get { number("autoLockMinutes", Self.limits.autoLock, 0) }
        set { defaults.set(min(1440, max(0, newValue)), forKey: "autoLockMinutes") }
    }
    var lockOnFocusLoss: Bool {
        get { defaults.bool(forKey: "lockOnFocusLoss") }
        set { defaults.set(newValue, forKey: "lockOnFocusLoss") }
    }
    /// Screen lock, screen saver, sleep and switching to another user.
    var lockOnSystemLock: Bool {
        get { defaults.object(forKey: "lockOnSystemLock") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "lockOnSystemLock") }
    }
    /// Seconds a copied secret stays on the clipboard; 0 keeps it.
    var clipboardSeconds: Int {
        get { number("clipboardSeconds", Self.limits.clipboard, 30) }
        set { defaults.set(min(600, max(0, newValue)), forKey: "clipboardSeconds") }
    }

    /// Sends the domain of an entry's web address to icon.horse to fetch its
    /// icon. Off until turned on: the request tells that service which sites
    /// the database holds.
    var downloadSiteIcons: Bool {
        get { defaults.bool(forKey: "downloadSiteIcons") }
        set { defaults.set(newValue, forKey: "downloadSiteIcons") }
    }

    var generator: PasswordOptions {
        get {
            let flag = { (key: String) in self.defaults.object(forKey: "generator." + key) as? Bool ?? true }
            return PasswordOptions(
                length: UInt32(number("generator.length", 4...128, 20)), upper: flag("upper"),
                lower: flag("lower"), digits: flag("digits"), symbols: flag("symbols"),
                excludeSimilar: flag("excludeSimilar"))
        }
        set {
            defaults.set(Int(min(128, max(4, newValue.length))), forKey: "generator.length")
            for (key, value) in [
                ("upper", newValue.upper), ("lower", newValue.lower), ("digits", newValue.digits),
                ("symbols", newValue.symbols), ("excludeSimilar", newValue.excludeSimilar),
            ] {
                defaults.set(value, forKey: "generator." + key)
            }
        }
    }

    private static func account(_ vault: URL) -> String { vault.standardizedFileURL.path }

    func touchID(for vault: URL) -> Bool { defaults.bool(forKey: "touchID:" + Self.account(vault)) }
    func setTouchID(_ on: Bool, for vault: URL) {
        let key = "touchID:" + Self.account(vault)
        if on { defaults.set(true, forKey: key) } else { defaults.removeObject(forKey: key) }
    }

    /// The user agreed that changes turn this file from KDBX 4.0 into 4.1.
    func converts(_ vault: URL) -> Bool { defaults.bool(forKey: "convert:" + Self.account(vault)) }
    func setConverts(_ on: Bool, for vault: URL) {
        let key = "convert:" + Self.account(vault)
        if on { defaults.set(true, forKey: key) } else { defaults.removeObject(forKey: key) }
    }

    /// The key file last used for this database, if it still exists.
    func keyFile(for vault: URL) -> URL? {
        guard let path = defaults.string(forKey: "keyFile:" + Self.account(vault)),
            FileManager.default.fileExists(atPath: path)
        else { return nil }
        return URL(fileURLWithPath: path)
    }
    /// Key files of every database, for checks before a file is replaced.
    var keyFiles: [String] {
        let all = defaults.dictionaryRepresentation()
        return all.keys.filter { $0.hasPrefix("keyFile:") }.compactMap { all[$0] as? String }
    }
    func setKeyFile(_ key: URL?, for vault: URL) {
        let name = "keyFile:" + Self.account(vault)
        if let key {
            defaults.set(key.standardizedFileURL.path, forKey: name)
        } else {
            defaults.removeObject(forKey: name)
        }
    }

    /// The database opened last, offered again at the next start.
    var lastDatabase: URL? {
        get { defaults.string(forKey: "lastDatabase").map { URL(fileURLWithPath: $0) } }
        set {
            if let newValue {
                defaults.set(Self.account(newValue), forKey: "lastDatabase")
            } else {
                defaults.removeObject(forKey: "lastDatabase")
            }
        }
    }

    /// Removes Touch ID flags, key file bindings and everything else kept
    /// about particular databases.
    @discardableResult
    func forgetDatabases() -> Int {
        let keys = defaults.dictionaryRepresentation().keys.filter {
            $0 == "lastDatabase" || $0.hasPrefix("collapsed:") || $0.hasPrefix("convert:")
                || $0.hasPrefix("touchID:") || $0.hasPrefix("keyFile:")
        }
        keys.forEach(defaults.removeObject(forKey:))
        return keys.count
    }

    var notices: [RecoveryNotice] {
        get {
            (defaults.data(forKey: "recoveryNotices")).flatMap {
                try? JSONDecoder().decode([RecoveryNotice].self, from: $0)
            } ?? []
        }
        set { defaults.set(try? JSONEncoder().encode(newValue), forKey: "recoveryNotices") }
    }

    /// Reads the app-wide settings of Kivarion 1.8 from its WebKit storage
    /// without changing it. Touch ID and key file bindings are not taken:
    /// they are enabled again per database. Returns the settings imported.
    @discardableResult
    func importLegacy(from folder: URL = Preferences.legacyFolder) -> [String] {
        guard let values = Self.legacyValues(in: folder) else { return [] }
        return applyLegacy(values)
    }
    func applyLegacy(_ values: [String: String]) -> [String] {
        var imported: [String] = []
        if let text = values["kivarion-theme"], let choice = Theme(rawValue: text) {
            theme = choice
            imported.append("theme")
        }
        if let text = values["kivarion-backup-depth"], let depth = Int(text) {
            backupDepth = depth
            imported.append("backup depth")
        }
        // Early versions called the creation date "date".
        if let text = values["kivarion-sort-by"],
            let field = EntryOrder.Field(rawValue: text == "date" ? "created" : text)
        {
            order = EntryOrder(field: field, descending: values["kivarion-sort-desc"] == "true")
            imported.append("sort order")
        }
        if let text = values["kivarion-autolock-timeout"], let minutes = Int(text) {
            autoLockMinutes = minutes
            imported.append("auto-lock")
        }
        if let text = values["kivarion-lock-on-focus-loss"] {
            lockOnFocusLoss = text == "true"
            imported.append("lock on focus loss")
        }
        if let text = values["kivarion-clipboard-timeout"], let seconds = Int(text) {
            clipboardSeconds = seconds
            imported.append("clipboard timeout")
        }
        if let text = values["kivarion-download-site-icons"] {
            downloadSiteIcons = text != "false"
            imported.append("site icons")
        }
        if let text = values["kivarion-password-generator-options"],
            let saved = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any]
        {
            var options = generator
            if let length = saved["length"] as? Int { options.length = UInt32(min(128, max(4, length))) }
            if let flag = saved["upper"] as? Bool { options.upper = flag }
            if let flag = saved["lower"] as? Bool { options.lower = flag }
            if let flag = saved["numbers"] as? Bool { options.digits = flag }
            if let flag = saved["symbols"] as? Bool { options.symbols = flag }
            if let flag = saved["excludeSimilar"] as? Bool { options.excludeSimilar = flag }
            generator = options
            imported.append("password generator")
        }
        return imported
    }

    nonisolated static var legacyFolder: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/WebKit/us.blokhin.kivarion/WebsiteData", isDirectory: true)
    }

    /// WebKit keeps local storage in SQLite, values in UTF-16LE.
    nonisolated static func legacyValues(in folder: URL) -> [String: String]? {
        let files = FileManager.default
        var candidates: [URL] = []
        if let names = try? files.contentsOfDirectory(
            atPath: folder.appendingPathComponent("LocalStorage").path)
        {
            candidates += names.filter { $0.hasSuffix(".localstorage") }.map {
                folder.appendingPathComponent("LocalStorage").appendingPathComponent($0)
            }
        }
        let modern = folder.appendingPathComponent("Default")
        for top in (try? files.contentsOfDirectory(atPath: modern.path)) ?? [] {
            let outer = modern.appendingPathComponent(top)
            for inner in (try? files.contentsOfDirectory(atPath: outer.path)) ?? [] {
                let file = outer.appendingPathComponent(inner).appendingPathComponent(
                    "LocalStorage/localstorage.sqlite3")
                if files.fileExists(atPath: file.path) { candidates.append(file) }
            }
        }
        let wanted = [
            "kivarion-autolock-timeout", "kivarion-lock-on-focus-loss", "kivarion-clipboard-timeout",
            "kivarion-download-site-icons", "kivarion-password-generator-options", "kivarion-theme",
            "kivarion-backup-depth", "kivarion-sort-by", "kivarion-sort-desc",
        ]
        for file in candidates {
            var db: OpaquePointer?
            var uri = URLComponents()
            uri.scheme = "file"
            uri.path = file.path
            uri.queryItems = [URLQueryItem(name: "immutable", value: "1")]
            guard let location = uri.string,
                sqlite3_open_v2(location, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, nil) == SQLITE_OK
            else {
                sqlite3_close(db)
                continue
            }
            defer { sqlite3_close(db) }
            var statement: OpaquePointer?
            guard sqlite3_prepare_v2(db, "SELECT key, value FROM ItemTable", -1, &statement, nil) == SQLITE_OK
            else { continue }
            defer { sqlite3_finalize(statement) }
            var values: [String: String] = [:]
            while sqlite3_step(statement) == SQLITE_ROW {
                guard let key = sqlite3_column_text(statement, 0).map({ String(cString: $0) }),
                    wanted.contains(key), let blob = sqlite3_column_blob(statement, 1)
                else { continue }
                let data = Data(bytes: blob, count: Int(sqlite3_column_bytes(statement, 1)))
                values[key] = String(data: data, encoding: .utf16LittleEndian)
            }
            if !values.isEmpty { return values }
        }
        return nil
    }
}

/// Told after the next unlock: a lock could not wait for the queue.
struct RecoveryNotice: Codable, Equatable {
    var vault: String?
    var recovery: String?
    var date: Date
    var reason: String
}
