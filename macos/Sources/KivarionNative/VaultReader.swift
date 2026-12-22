import Foundation

/// A new object for each attempt. Neither the old reader nor its session can be reused.
public final class VaultReader: Sendable {
    private let handle = VaultSession()

    public init() {}

    public func openVault(file: URL, password: String?, keyFile: Data? = nil) async throws -> VaultInfo {
        guard file.isFileURL else { throw VaultError.Access }
        return try await withTaskCancellationHandler {
            let result = try await Task.detached(priority: .userInitiated) { [handle] in
                try handle.openVault(path: file.path, password: password, keyFile: keyFile)
            }.value
            guard !Task.isCancelled else { throw VaultError.Cancelled }
            return result
        } onCancel: { [handle] in
            handle.lock()
        }
    }

    public func listGroups() throws -> [GroupRow] { try handle.listGroups() }

    public func listEntries(groupId: String, offset: UInt32 = 0, limit: UInt32 = 100) throws -> [EntryRow] {
        try handle.listEntries(groupId: groupId, offset: offset, limit: limit)
    }

    public func getEntry(entryId: String) throws -> EntryDetail {
        try handle.getEntry(entryId: entryId)
    }

    public func lock() { handle.lock() }
}

// Do not let interpolation, dump or reflected test failures print vault content.
extension GroupRow: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "GroupRow(redacted)" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: [:]) }
}

extension EntryRow: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "EntryRow(redacted)" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: [:]) }
}

extension EntryDetail: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "EntryDetail(redacted)" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: [:]) }
}

extension DisplayField: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "DisplayField(redacted)" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: [:]) }
}
