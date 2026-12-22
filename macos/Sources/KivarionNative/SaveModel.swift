import AppKit
import Foundation

/// Display and commands for the Rust write queue. Rust decides when and what
/// to write; this file only reports its state and forwards explicit choices.
extension VaultModel {
    /// Follows the queue of `reader` until it closes or is replaced.
    func watch(_ reader: VaultSession) {
        reader.setBackupDepth(depth:UInt32(preferences.backupDepth))
        statusTask?.cancel()
        status = try? reader.saveStatus()
        statusTask = Task { [weak self] in
            var epoch = UInt64.max
            while !Task.isCancelled {
                let seen = epoch
                guard
                    let next = try? await Task.detached(priority: .utility, operation: {
                        try reader.waitStatus(epoch: seen, timeoutMs: 1000)
                    }).value,
                    let self, self.session === reader, !Task.isCancelled
                else { return }
                if next.epoch != seen { self.apply(next) }
                epoch = next.epoch
            }
        }
    }

    func apply(_ next: SaveStatus) {
        // A status read before a newer one must not replace it.
        if let status, next.epoch < status.epoch { return }
        status = next
        runAfterSave()
    }

    /// The queue as it is now, not as last reported.
    func refreshStatus() {
        if let session, let next = try? session.saveStatus() { apply(next) }
    }

    private func runAfterSave() {
        // A later failure does not undo what an earlier write put in the
        // file; only a write the system did not confirm still has to wait.
        guard let status, status.problem != .unconfirmed else { return }
        runAfterSave(through: status.saved)
    }

    private func runAfterSave(through revision: UInt64) {
        let due = afterSave.filter { $0.revision <= revision }
        afterSave.removeAll { $0.revision <= revision }
        for item in due { item.action() }
    }

    var saveLabel: String {
        guard let info else { return "" }
        if info.canConvert { return "KDBX 4.0" }
        if info.readOnly { return "Read-only" }
        switch status?.state {
        case .saved?: return status?.autosave == true ? "Saved" : "In memory"
        case .pending?: return "Unsaved changes"
        case .saving?: return "Saving…"
        case .failed?: return "Save failed"
        case .conflict?: return "Conflict"
        case .reloading?: return "Reloading…"
        case .unsaved?: return "Not saved"
        case nil: return ""
        }
    }

    var problemText: String? {
        guard let status, let problem = status.problem else { return nil }
        let detail = status.detail ?? ""
        switch problem {
        case .conflict:
            return "The file was changed by another program. Nothing was overwritten."
        case .locked:
            return "Another Kivarion window or app is saving this file. Wait a moment, then retry."
        case .access:
            return "Could not write the file. The file and its backups are unchanged."
        case .noSpace:
            return "The disk is full. The file and its backups are unchanged."
        case .verification:
            return "The written data did not match. The file is unchanged."
        case .link:
            return "A link or folder is in the way: \(detail). Nothing was changed."
        case .backup:
            return "Backup rotation failed. The file and all backups were left as they were."
        case .rollback:
            return "Backup rotation failed and some backups could not be put back:\n\(detail)"
        case .unconfirmed:
            return "The file was saved, but the system did not confirm it is on disk. Retry to write it again."
        }
    }

    private func report(_ error: Error) {
        switch error as? VaultError {
        case .Credentials?: self.error = "The password or key file does not open this file."
        case .Busy?: self.error = "Wait for the current operation to finish."
        case .Invalid?: self.error = "This file cannot be used here."
        default: self.error = Self.message(error)
        }
    }

    func retrySave() {
        guard let session else { return }
        do {
            try session.retry()
            status = try session.saveStatus()
        } catch { report(error) }
    }

    func overwriteFile() {
        guard let session, status?.state == .conflict,
            ask(
                "Replace the file changed by another program?",
                "Your version replaces theirs. Their version becomes the newest backup.", "Overwrite", destructive: true)
        else { return }
        do {
            try session.overwrite()
            status = try session.saveStatus()
        } catch { report(error) }
    }

    /// Takes the file as it is on disk, discarding unsaved changes.
    func reloadFromDisk() async {
        guard let reader = session, busy == nil,
            ask(
                "Discard unsaved changes and reload the file?",
                "Changes that are not in the file, including a new password or key file, are lost.",
                "Reload", destructive: true),
            resolveDraft(.discard)
        else { return }
        busy = "Reloading…"
        error = nil
        // Out of reach of status updates: after a reload every revision
        // counts as saved, the discarded ones included.
        let waiting = afterSave
        afterSave = []
        do {
            let written = try await Task.detached(priority: .userInitiated) { try reader.reload() }.value
            guard session === reader else { return }
            afterSave = waiting
            runAfterSave(through: written)
            afterSave = []
            reloadTree()
        } catch {
            guard session === reader else { return }
            afterSave = waiting
            report(error)
        }
        busy = nil
        refreshStatus()
    }

    func reloadTree() {
        guard let session else { return }
        do {
            groups = try session.listGroups()
            if let id = groupID, !groups.contains(where: { $0.id == id }) { groupID = nil }
            changed(group: groupID ?? groups.first?.id ?? "", entry: entryID)
        } catch { report(error) }
    }

    func listBackups() -> [BackupFile] {
        (try? session?.backups()) ?? []
    }

    /// Prepares the backup without touching the session, asks, then accepts
    /// it as a change that the queue writes. Returns an error message.
    func restore(_ backup: BackupFile, password: String?, keyFile: URL?) async -> String? {
        guard let reader = session, busy == nil, resolveDraft() else { return "Finish the current operation first." }
        busy = "Preparing backup…"
        defer { busy = nil }
        do {
            let path = backup.path
            let key = keyFile?.path
            let candidate = try await Task.detached(priority: .userInitiated) {
                try reader.prepareRestore(path: path, password: password, keyPath: key)
            }.value
            guard session === reader else { return nil }
            busy = nil
            guard
                ask(
                    "Restore this backup?",
                    "It contains \(candidate.entryCount()) entries in \(candidate.groupCount()) groups. "
                        + "It replaces the current groups and entries and is saved with the current credentials. "
                        + "The current file becomes the newest backup.", "Restore", destructive: true)
            else { return nil }
            busy = "Waiting for earlier changes…"
            do {
                try await accept(candidate, reader, discard: false)
            } catch VaultError.Unsaved {
                guard session === reader else { return nil }
                refreshStatus()
                busy = nil
                guard
                    ask(
                        "Discard changes that could not be saved?",
                        "\(problemText ?? "The last changes are not in the file.") Restoring now loses these changes: "
                            + "they are in no file and no backup. To keep them, cancel and choose Retry or Save Copy…",
                        "Discard and Restore", destructive: true)
                else { return "Nothing was restored. The unsaved changes are still in memory." }
                busy = "Restoring…"
                try await accept(candidate, reader, discard: true)
            }
            guard session === reader else { return nil }
            reloadTree()
            return nil
        } catch {
            switch error as? VaultError {
            case .Credentials?: return "This backup uses a different password or key file. Enter them and try again."
            case .Invalid?: return "Only backups of the open file can be restored."
            case .Format?: return "This backup cannot be restored by this version."
            case .Busy?: return "Wait for the current operation to finish."
            default: return Self.message(error)
            }
        }
    }

    private func accept(_ candidate: RestoreCandidate, _ reader: VaultSession, discard: Bool) async throws {
        try await Task.detached(priority: .userInitiated) {
            try reader.acceptRestore(candidate: candidate, discard: discard)
        }.value
    }

    /// Replaces the whole key. Bindings update only after the file is written.
    func changeKey(
        currentPassword: String?, currentKey: URL?, newPassword: String?, keyFile: KeyFileChange
    ) async -> String? {
        guard let reader = session, busy == nil, resolveDraft() else { return "Finish the current operation first." }
        busy = "Checking credentials…"
        defer { busy = nil }
        do {
            let current = currentKey?.path
            let revision = try await Task.detached(priority: .userInitiated) {
                try reader.changeKey(
                    currentPassword: currentPassword, currentKeyPath: current, newPassword: newPassword,
                    keyFile: keyFile)
            }.value
            guard session === reader else { return nil }
            if let current { sessionKeys.insert(current) }
            if case .replace(let path) = keyFile { sessionKeys.insert(path) }
            if let revision, let file, status?.autosave == true {
                afterSave.append(
                    (
                        revision,
                        { [weak self] in
                            guard let self, self.session === reader else { return }
                            self.credentialsCommitted(file, password: newPassword, keyFile: keyFile)
                        }
                    ))
            }
            refreshStatus()
            return nil
        } catch {
            switch error as? VaultError {
            case .Credentials?: return "The current password or key file is incorrect."
            case .Invalid?: return "A database needs a password or a key file. Set a password before removing the key file."
            case .Access?: return "Cannot read the selected key file."
            default: return Self.message(error)
            }
        }
    }
}
