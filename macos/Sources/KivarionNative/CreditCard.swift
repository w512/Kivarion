import Foundation

/// The credit card template of Kivarion 1.8 (`src/creditCard.js`). An entry
/// is a card only when it carries the marker `Kivarion.EntryTemplate =
/// credit-card:v1`; the field names alone never make it one.
enum CreditCard {
    static let template = "credit-card:v1"
    struct Field {
        let key: String
        let label: String
        let secret: Bool
        let placeholder: String
    }
    static let fields = [
        Field(key: "Cardholder", label: "Cardholder", secret: false, placeholder: ""),
        Field(key: "Card Number", label: "Card number", secret: true, placeholder: "1234 5678 9012 3456"),
        Field(key: "Expiry Date", label: "Expiry date", secret: false, placeholder: "MM/YY"),
        Field(key: "CVV/CVC", label: "CVV/CVC", secret: true, placeholder: ""),
        Field(key: "PIN", label: "PIN", secret: true, placeholder: ""),
        Field(key: "Bank", label: "Bank", secret: false, placeholder: ""),
    ]
    static let keys = Set(fields.map(\.key))
    static let maxDigits = 19
    static let minDigits = 12

    /// Digits, spaces and dashes only: anything else is kept as typed.
    private static func plain(_ text: String) -> Bool {
        text.allSatisfy { $0.isASCII && ($0.isNumber || $0 == " " || $0 == "-") }
    }

    /// Groups of four for reading; the stored digits, leading zeros
    /// included, are not changed.
    static func formatNumber(_ value: String) -> String {
        guard plain(value) else { return value }
        var out = ""
        for (i, digit) in value.filter(\.isNumber).enumerated() {
            if i > 0 && i % 4 == 0 { out.append(" ") }
            out.append(digit)
        }
        return out
    }

    /// What a payment form expects: the digits alone.
    static func numberForCopy(_ value: String) -> String {
        plain(value) ? value.filter(\.isNumber) : value
    }

    /// While typing: at most 19 digits, grouped.
    static func numberInput(_ value: String) -> String {
        guard plain(value) else { return value }
        return formatNumber(String(value.filter(\.isNumber).prefix(maxDigits)))
    }

    static func passesLuhn(_ digits: String) -> Bool {
        let values = digits.compactMap(\.wholeNumberValue)
        guard !values.isEmpty, values.count == digits.count else { return false }
        var sum = 0
        for (i, value) in values.reversed().enumerated() {
            var digit = value
            if i % 2 == 1 {
                digit *= 2
                if digit > 9 { digit -= 9 }
            }
            sum += digit
        }
        return sum % 10 == 0
    }

    static func isValidExpiry(_ value: String) -> Bool {
        value.range(of: #"^(0[1-9]|1[0-2])/\d{2}$"#, options: .regularExpression) != nil
    }

    /// `8/29`, `08-2029`, `0829` → `08/29`; nil when it is not a date.
    static func normalizeExpiry(_ value: String) -> String? {
        let text = value.trimmingCharacters(in: .whitespaces)
        let patterns = [#"^(\d{1,2})\s*[/.-]\s*(\d{2}|\d{4})$"#, #"^(\d{2})(\d{2}|\d{4})$"#]
        for pattern in patterns {
            guard let regex = try? NSRegularExpression(pattern: pattern),
                let match = regex.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)),
                let m = Range(match.range(at: 1), in: text), let y = Range(match.range(at: 2), in: text),
                let month = Int(text[m]), (1...12).contains(month)
            else { continue }
            var year = String(text[y])
            if year.count == 4 {
                guard year.hasPrefix("20") else { return nil }
                year = String(year.suffix(2))
            }
            return String(format: "%02d/", month) + year
        }
        return nil
    }

    static func isExpired(_ value: String, now: Date = Date()) -> Bool {
        guard let normal = normalizeExpiry(value), isValidExpiry(normal),
            let month = Int(normal.prefix(2)), let year = Int(normal.suffix(2)).map({ 2000 + $0 })
        else { return false }
        let today = Calendar(identifier: .gregorian).dateComponents([.year, .month], from: now)
        guard let thisYear = today.year, let thisMonth = today.month else { return false }
        return year < thisYear || (year == thisYear && month < thisMonth)
    }

    /// Blocks saving: an expiry date that is not MM/YY.
    static func error(_ key: String, _ value: String) -> String? {
        key == "Expiry Date" && !value.isEmpty && !isValidExpiry(value) ? "Use the MM/YY format, e.g. 08/29." : nil
    }

    /// Shown, but saving is still allowed.
    static func warning(_ key: String, _ value: String, now: Date = Date()) -> String? {
        if key == "Card Number", !value.isEmpty, plain(value) {
            let digits = value.filter(\.isNumber)
            if digits.count < minDigits { return "This card number looks too short. You can still save it." }
            if !passesLuhn(digits) {
                return "This card number fails the Luhn check — look for a typo. You can still save it."
            }
        }
        if key == "Expiry Date", isExpired(value, now: now) { return "This card has expired." }
        return nil
    }
}

/// The 69 standard KDBX icons (`IconID` 0–68), drawn with SF Symbols. The
/// file stores only the number; every client uses its own artwork.
enum StandardIcons {
    static let all: [(name: String, symbol: String)] = [
        ("Key", "key"), ("World", "globe"), ("Warning", "exclamationmark.triangle"),
        ("Network Server", "server.rack"), ("Marked Directory", "folder.badge.gearshape"),
        ("User Communication", "bubble.left.and.bubble.right"), ("Parts", "puzzlepiece"),
        ("Notepad", "note.text"), ("World Socket", "powerplug"), ("Identity", "person.text.rectangle"),
        ("Paper Ready", "doc.text"), ("Digicam", "camera"), ("IR Communication", "antenna.radiowaves.left.and.right"),
        ("Multi Keys", "key.horizontal"), ("Energy", "bolt"), ("Scanner", "scanner"),
        ("World Star", "star.circle"), ("CD-ROM", "opticaldisc"), ("Monitor", "display"),
        ("E-Mail", "envelope"), ("Configuration", "slider.horizontal.3"), ("Clipboard Ready", "doc.on.clipboard"),
        ("Paper New", "doc.badge.plus"), ("Screen", "tv"), ("Energy Careful", "bolt.trianglebadge.exclamationmark"),
        ("E-Mail Box", "tray"), ("Disk", "externaldrive"), ("Drive", "internaldrive"),
        ("Paper Q", "questionmark.folder"), ("Terminal Encrypted", "terminal.fill"), ("Console", "terminal"),
        ("Printer", "printer"), ("Program Icons", "square.grid.2x2"), ("Run", "play"),
        ("Settings", "gearshape"), ("World Computer", "network"), ("Archive", "archivebox"),
        ("Homebanking", "building.columns"), ("Drive Windows", "cylinder"), ("Clock", "clock"),
        ("E-Mail Search", "envelope.badge"), ("Paper Flag", "flag"), ("Memory", "memorychip"),
        ("Trash Bin", "trash"), ("Note", "note"), ("Expired", "calendar.badge.exclamationmark"),
        ("Info", "info.circle"), ("Package", "shippingbox"), ("Folder", "folder"),
        ("Folder Open", "folder.fill"), ("Folder Package", "archivebox.fill"), ("Lock Open", "lock.open"),
        ("Paper Locked", "lock.doc"), ("Checked", "checkmark.circle"), ("Pen", "pencil"),
        ("Thumbnail", "photo"), ("Book", "book"), ("List", "list.bullet"), ("User Key", "person.badge.key"),
        ("Tool", "wrench.and.screwdriver"), ("Home", "house"), ("Star", "star"), ("Tux", "bird"),
        ("Feather", "leaf"), ("Apple", "apple.logo"), ("Wiki", "books.vertical"), ("Money", "banknote"),
        ("Certificate", "rosette"), ("BlackBerry", "iphone"),
    ]

    /// A file from another program may hold an id outside the range.
    static func symbol(_ id: UInt32) -> String {
        Int(id) < all.count ? all[Int(id)].symbol : all[0].symbol
    }
    static func name(_ id: UInt32) -> String { Int(id) < all.count ? all[Int(id)].name : "Icon \(id)" }
}

/// An address that opens in the browser: http(s), with a host and without
/// credentials. Anything else is only shown and copied.
func verifiedLink(_ text: String) -> URL? {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty, !trimmed.contains(where: { $0.isWhitespace }) else { return nil }
    let candidate = trimmed.contains("://") ? trimmed : "https://" + trimmed
    guard let parts = URLComponents(string: candidate), let scheme = parts.scheme?.lowercased(),
        scheme == "http" || scheme == "https", let host = parts.host, !host.isEmpty,
        parts.user == nil, parts.password == nil, let url = parts.url
    else { return nil }
    return url
}

/// KeePass has no e-mail field; a custom field by one of these names is
/// shown beside the username.
func isEmailField(_ name: String) -> Bool {
    ["email", "e-mail", "e mail", "mail"].contains(name.trimmingCharacters(in: .whitespaces).lowercased())
}
