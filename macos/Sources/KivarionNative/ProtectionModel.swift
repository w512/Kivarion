import AppKit
import Foundation

extension Preferences {
    /// Tests never write the settings of the installed client.
    static let shared: Preferences = {
        guard ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil else {
            return Preferences()
        }
        let name = KeychainBiometrics.service + ".tests"
        UserDefaults.standard.removePersistentDomain(forName: name)
        return Preferences(
            defaults: UserDefaults(suiteName: name) ?? .standard,
            recoveryFolder: FileManager.default.temporaryDirectory.appendingPathComponent(
                "KivarionRecovery-" + UUID().uuidString))
    }()
}

/// Locking, closing and quitting, Touch ID and the clipboard.
extension VaultModel {
    // MARK: Lock, close and quit

    /// Carries out a lock, a window close or a quit requested by the person.
    /// Data is hidden at once and commands stop. The queue is written first;
    /// if it cannot be, they choose between a copy, staying, or losing the
    /// changes. A second request while one runs joins it instead of asking
    /// again.
    func requestExit(_ kind: ExitKind, done: @escaping (Bool) -> Void = { _ in }) {
        if exiting != nil || autoLocking {
            if kind == .quit, !autoLocking {
                exiting = .quit
                exitDone.append(done)
            } else {
                done(false)
            }
            return
        }
        guard info != nil || opening else {
            if kind != .quit { lock() }
            clipboard.clear()
            done(true)
            return
        }
        guard busy == nil, resolveDraft() else {
            done(false)
            return
        }
        exiting = kind
        exitDone = [done]
        covered = true
        conceal()
        refreshStatus()
        guard dirty else { return finishExit(true) }
        if let status, status.autosave, status.problem == nil, let reader = session {
            busy = "Saving changes…"
            Task { [weak self] in
                let result = try? await Task.detached(priority: .userInitiated) { try reader.flush() }.value
                guard let self, self.session === reader, self.exiting != nil, !self.autoLocking else { return }
                self.busy = nil
                if let result { self.apply(result) }
                if self.dirty { self.decideExit() } else { self.finishExit(true) }
            }
        } else {
            decideExit()
        }
    }

    func requestLock() { requestExit(.lock) }

    private func decideExit() {
        guard let kind = exiting else { return }
        let autosave = status?.autosave == true
        let decision =
            exitDecision?()
            ?? {
                let prompt = NSAlert()
                prompt.messageText =
                    autosave ? "Changes could not be saved to the file" : "Save your changes to a new file?"
                prompt.informativeText =
                    (autosave
                    ? "\(problemText ?? "The last changes are not in the file.") The file keeps its last saved version."
                    : "Changes are only in memory. Discarding them leaves the original unchanged.")
                    + (kind == .close
                        ? " Hiding the window keeps them in memory until you lock or quit."
                        : " Save a copy, or discard them.")
                let titles =
                    kind == .close
                    ? ["Save Copy…", "Keep Window Open", "Hide Window"]
                    : ["Save Copy…", "Cancel", kind == .quit ? "Quit and Discard" : "Lock and Discard"]
                for title in titles { prompt.addButton(withTitle: title) }
                prompt.buttons.last?.hasDestructiveAction = kind != .close
                switch prompt.runModal() {
                case .alertFirstButtonReturn: return .saveCopy
                case .alertThirdButtonReturn: return .discard
                default: return .cancel
                }
            }()
        guard exiting != nil, !autoLocking else { return }
        switch decision {
        case .saveCopy:
            covered = false
            chooseCopy(after: { [weak self] in self?.finishExit(true) })
            if !saving, exiting != nil { finishExit(false) }
        case .discard: finishExit(true)
        case .cancel: finishExit(false)
        }
    }

    func finishExit(_ ok: Bool) {
        let kind = exiting
        let handlers = exitDone
        exiting = nil
        exitDone = []
        busy = nil
        if ok && kind != .close { lock() } else { covered = false }
        handlers.forEach { $0(ok) }
    }

    // MARK: Automatic lock

    func sessionStarted() {
        lastActivity = Date()
        scheduleAutoLock()
        refreshNotice()
    }

    func activity() { lastActivity = Date() }

    func preferencesChanged() {
        session?.setBackupDepth(depth:UInt32(preferences.backupDepth))
        NSApp?.appearance=preferences.theme.appearance
        scheduleAutoLock()
        objectWillChange.send()
    }

    private var lockAfter: TimeInterval? {
        if let autoLockInterval { return autoLockInterval }
        let minutes = preferences.autoLockMinutes
        return minutes > 0 ? TimeInterval(minutes * 60) : nil
    }

    func scheduleAutoLock() {
        lockTimer?.invalidate()
        lockTimer = nil
        guard info != nil, let after = lockAfter else { return }
        let timer = Timer(fire: lastActivity.addingTimeInterval(after), interval: 0, repeats: false) {
            [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, let after = self.lockAfter else { return }
                if Date() >= self.lastActivity.addingTimeInterval(after) {
                    self.autoLock("The database was locked after a period of inactivity.")
                } else {
                    self.scheduleAutoLock()
                }
            }
        }
        // Common modes: also while an alert or a panel is open.
        RunLoop.main.add(timer, forMode: .common)
        lockTimer = timer
    }

    /// Runs an operation that takes focus away from the window, such as a
    /// Touch ID prompt, without it counting as leaving the app.
    func withSystemInteraction<T>(_ work: () async throws -> T) async rethrows -> T {
        interactions += 1
        defer { interactions -= 1 }
        return try await work()
    }

    func focusLost() {
        guard preferences.lockOnFocusLoss, info != nil || opening else { return }
        focusTimer?.invalidate()
        focusTimer = nil
        guard interactions > 0 else {
            return autoLock("The database was locked when you switched to another app.")
        }
        // A system prompt holds focus. Look again later: a real switch made
        // during the prompt must still lock.
        let timer = Timer(timeInterval: focusRecheck, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.focusTimer = nil
                if !self.isActive() { self.focusLost() }
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        focusTimer = timer
    }

    func focusReturned() {
        focusTimer?.invalidate()
        focusTimer = nil
        activity()
    }

    func systemLocked() {
        guard preferences.lockOnSystemLock else { return }
        autoLock("The database was locked when the Mac locked or went to sleep.")
    }

    /// Locks without asking anything. Data is hidden at once and any open
    /// alert or panel is closed. Changes the queue can write in
    /// `autoLockWait` are written; whatever it cannot write goes to an
    /// encrypted recovery copy, and the next unlock says so.
    func autoLock(_ reason: String) {
        guard info != nil || opening, !autoLocking else { return }
        autoLocking = true
        covered = true
        if NSApp.modalWindow != nil { NSApp.abortModal() }
        conceal()
        draft = nil
        showSettings = false
        showRestore = false
        showKeyChange = false
        let reader = session
        refreshStatus()
        let unsaved = info != nil && dirty
        Task { [weak self] in
            guard let self else { return }
            var kept = true
            if let reader, unsaved {
                if let status = self.status, status.autosave, status.problem == nil {
                    if let flushed = await self.flush(reader, within: self.autoLockWait) { self.apply(flushed) }
                }
                if self.dirty { kept = await self.writeRecovery(reader, reason) }
            }
            guard self.autoLocking else { return }
            let handlers = self.exitDone
            self.exiting = nil
            self.exitDone = []
            self.autoLocking = false
            self.lock()
            handlers.forEach { $0(kept) }
        }
    }

    private func flush(_ reader: VaultSession, within seconds: TimeInterval) async -> SaveStatus? {
        await withTaskGroup(of: SaveStatus?.self) { group in
            group.addTask { try? await Task.detached(priority: .userInitiated) { try reader.flush() }.value }
            group.addTask {
                try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
                return nil
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first ?? (try? reader.saveStatus())
        }
    }

    /// Returns false when the changes could not be kept anywhere.
    private func writeRecovery(_ reader: VaultSession, _ reason: String) async -> Bool {
        let folder = preferences.recoveryFolder
        let stamp = Self.stamp.string(from: Date())
        let name = (file?.deletingPathExtension().lastPathComponent ?? newName) + " recovery " + stamp + ".kdbx"
        let target = folder.appendingPathComponent(name)
        let problem = problemText ?? "The last changes were not saved to the file yet."
        var written = false
        do {
            try FileManager.default.createDirectory(
                at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            try await Task.detached(priority: .userInitiated) { try reader.writeRecovery(path: target.path) }.value
            written = true
        } catch {}
        var notices = preferences.notices
        notices.append(
            RecoveryNotice(
                vault: file?.standardizedFileURL.path, recovery: written ? target.path : nil, date: Date(),
                reason: reason + " " + problem))
        preferences.notices = notices
        return written
    }

    static let stamp: DateFormatter = {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.dateFormat = "yyyy-MM-dd HHmmss"
        return format
    }()

    /// A notice for the open database, or, on the unlock screen, one for a
    /// database that never had a file.
    func refreshNotice() {
        let vault = info == nil ? nil : file?.standardizedFileURL.path
        notice = preferences.notices.first { $0.vault == vault && (vault != nil || info == nil) }
    }

    func dismissNotice() {
        guard let notice else { return }
        preferences.notices = preferences.notices.filter { $0 != notice }
        refreshNotice()
    }

    func noticeText(_ notice: RecoveryNotice) -> String {
        let when = DateFormatter.localizedString(from: notice.date, dateStyle: .medium, timeStyle: .short)
        if let recovery = notice.recovery {
            return "\(notice.reason) Changes made before \(when) were saved to an encrypted recovery copy "
                + "that opens with the credentials in use then: \(recovery)"
        }
        return "\(notice.reason) Changes made before \(when) could not be saved and were lost."
    }

    // MARK: Touch ID

    private static func account(_ vault: URL) -> String { vault.standardizedFileURL.path }

    func unlockWithTouchID() {
        guard let vault = file, info == nil, !opening, touchIDEnabled else { return }
        touchTicket += 1
        let ticket = touchTicket
        let store = biometrics
        opening = true
        error = nil
        touchTask = Task { [weak self] in
            do {
                let secret = try await self?.withSystemInteraction {
                    try await store.load(account: Self.account(vault))
                }
                // A lock or another file while the prompt was open: the
                // secret is dropped.
                guard let self, let secret, self.touchTicket == ticket, self.file == vault, self.info == nil
                else { return }
                self.opening = false
                self.password = secret
                self.unlock(viaTouchID: true)
            } catch {
                guard let self, self.touchTicket == ticket, self.file == vault else { return }
                self.opening = false
                switch error as? BiometricError {
                case .cancelled?: break
                case .missing?: self.forgetTouchID(vault, stale: true)
                case .unavailable?: self.error = "Touch ID is not available. Enter your master password."
                default: self.error = "Touch ID unlock failed. Enter your master password."
                }
            }
        }
    }

    func forgetTouchID(_ vault: URL, stale: Bool) {
        biometrics.delete(account: Self.account(vault))
        preferences.setTouchID(false, for: vault)
        if file == vault { touchIDEnabled = false }
        if stale {
            error =
                "The password saved for Touch ID no longer opens this database. "
                + "Unlock with your master password to turn Touch ID on again."
        }
    }

    /// After a successful unlock: remembers the key file and saves or
    /// removes the password for Touch ID.
    func opened(_ vault: URL, password: String?, keyFile: URL?, viaTouchID: Bool) {
        preferences.setKeyFile(keyFile, for: vault)
        sessionStarted()
        if viaTouchID { return }
        if touchIDEnabled, let password, !password.isEmpty {
            saveTouchID(password, for: vault)
        } else if !touchIDEnabled, preferences.touchID(for: vault) {
            forgetTouchID(vault, stale: false)
        }
    }

    private func saveTouchID(_ password: String, for vault: URL) {
        let store = biometrics
        let reader = session
        Task { [weak self] in
            do {
                try await self?.withSystemInteraction {
                    try await store.save(password, account: Self.account(vault))
                }
                self?.preferences.setTouchID(true, for: vault)
            } catch {
                guard let self else { return }
                self.forgetTouchID(vault, stale: false)
                if self.session === reader, (error as? BiometricError) != .cancelled {
                    self.error = "Touch ID could not be turned on for this database."
                }
            }
        }
    }

    /// Runs once the file holds new credentials, never before.
    func credentialsCommitted(_ vault: URL, password: String?, keyFile: KeyFileChange) {
        switch keyFile {
        case .keep: break
        case .remove: preferences.setKeyFile(nil, for: vault)
        case .replace(let path): preferences.setKeyFile(URL(fileURLWithPath: path), for: vault)
        }
        if let password, !password.isEmpty, preferences.touchID(for: vault) {
            saveTouchID(password, for: vault)
        }
        if case .keep = keyFile {
            credentialsSaved?(vault, false)
        } else {
            credentialsSaved?(vault, true)
        }
    }

    func forgetSavedData(reset:Bool) async -> Bool {
        guard !resetting, interactions == 0, !opening, afterSave.isEmpty else {return false}
        resetting=true
        defer {resetting=false}
        let store=biometrics
        let removed=await Task.detached {store.deleteAll()}.value
        touchIDEnabled=false
        keyFile=nil
        preferences.forgetDatabases()
        if reset { preferences.resetSettings() }
        layoutRevision += 1
        preferencesChanged()
        return removed
    }

    // MARK: Clipboard

    func copyField(_ name: String) {
        guard let item = detail, let reader = session, !covered else { return }
        let id = item.row.id
        if name == "Title" {
            return putOnClipboard(item.row.title, name, secret: false)
        }
        if let field = item.fields.first(where: { $0.name == name }), let value = field.value {
            return putOnClipboard(value, name, secret: false)
        }
        Task { [weak self] in
            let value = try? await Task.detached(priority: .userInitiated) {
                try reader.reveal(entryId: id, name: name)
            }.value
            guard let self, let value, self.session === reader, self.entryID == id, !self.covered else { return }
            // A payment form wants the digits of a card number alone.
            let card = item.template == CreditCard.template && name == "Card Number"
            self.putOnClipboard(card ? CreditCard.numberForCopy(value) : value, name, secret: true)
        }
    }

    private func putOnClipboard(_ value: String, _ name: String, secret: Bool) {
        clipboard.copy(value, secret: secret, clearAfter: preferences.clipboardSeconds)
        copied = name
        copyTimer?.cancel()
        copyTimer = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            guard !Task.isCancelled else { return }
            self?.copied = nil
        }
    }
}
