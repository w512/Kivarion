import AppKit
import SwiftUI

/// Shown instead of all data while a lock or exit is carried out.
struct CoverView: View {
    let text: String
    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: "lock.fill").font(.system(size: 40)).foregroundStyle(.secondary)
            Text(text).foregroundStyle(.secondary)
            ProgressView().controlSize(.small)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color(nsColor: .windowBackgroundColor))
        .accessibilityElement(children: .combine)
    }
}

struct NoticeBanner: View {
    @ObservedObject var model: VaultModel
    let notice: RecoveryNotice
    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: notice.recovery == nil ? "exclamationmark.triangle.fill" : "lifepreserver")
                .foregroundStyle(.orange)
            Text(model.noticeText(notice)).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            if let path = notice.recovery {
                Button("Show in Finder") {
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                }
            }
            Button("Dismiss") { model.dismissNotice() }
        }
        .padding(12).background(Color.orange.opacity(0.12))
    }
}

struct SettingsView: View {
    @ObservedObject var model: VaultModel
    @Environment(\.dismiss) var dismiss
    @State private var counts = true
    @State private var theme = Preferences.Theme.system
    @State private var depth = 3
    @State private var importing = false
    @State private var autoLock = 0
    @State private var focus = false
    @State private var system = true
    @State private var clipboard = 30
    @State private var siteIcons = false
    @State private var updates = false
    @State private var result: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Settings").font(.title2.bold()).accessibilityAddTraits(.isHeader)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Picker("Appearance", selection: $theme) {
                        ForEach(Preferences.Theme.allCases, id: \.self) {
                            Text($0.rawValue.capitalized).tag($0)
                        }
                    }.pickerStyle(.segmented)
                    Toggle("Show entry counts in the group tree", isOn: $counts)
                    Divider()
                    Stepper(
                        "Keep \(depth) backup\(depth == 1 ? "" : "s") per database", value: $depth, in: 1...20)
                    Text("Reducing the limit removes older backups on the next save.").font(.caption)
                        .foregroundStyle(.secondary)
                    Divider()
                    Text("Security").font(.headline).accessibilityAddTraits(.isHeader)
                    Picker("Lock after inactivity", selection: $autoLock) {
                        Text("Never").tag(0)
                        ForEach([1, 5, 10, 15, 30, 60, 240], id: \.self) { Text("\($0) min").tag($0) }
                        if ![0, 1, 5, 10, 15, 30, 60, 240].contains(autoLock) {
                            Text("\(autoLock) min").tag(autoLock)
                        }
                    }
                    Toggle("Lock when switching to another app", isOn: $focus)
                    Toggle("Lock when the Mac locks or sleeps", isOn: $system)
                    Picker("Clear copied passwords after", selection: $clipboard) {
                        Text("Never").tag(0)
                        ForEach([10, 30, 60, 120, 300], id: \.self) { Text("\($0) s").tag($0) }
                        if ![0, 10, 30, 60, 120, 300].contains(clipboard) {
                            Text("\(clipboard) s").tag(clipboard)
                        }
                    }
                    Divider()
                    Text("Network").font(.headline).accessibilityAddTraits(.isHeader)
                    Toggle("Download site icons from icon.horse", isOn: $siteIcons)
                    Text(
                        "When you request an icon, Kivarion sends the site domain (for example, example.com) to icon.horse."
                    ).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if model.updates != nil {
                        Toggle("Check for updates automatically", isOn: $updates)
                        Text(
                            "Once a day, Kivarion asks GitHub for the latest version. GitHub sees your IP address and the installed version, nothing about your databases."
                        ).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Divider()
                    Text("Saved data").font(.headline).accessibilityAddTraits(.isHeader)
                    Text(
                        "Touch ID: \(model.biometrics.available ? model.biometrics.storage : "not available on this Mac")"
                    )
                    .font(.caption).foregroundStyle(.secondary)
                    HStack {
                        Button("Import from Kivarion 1.8") {
                            importing = true
                            Task {
                                let values = await Task.detached {
                                    Preferences.legacyValues(in: Preferences.legacyFolder)
                                }.value
                                defer { importing = false }
                                guard model.showSettings else { return }
                                let names = model.preferences.applyLegacy(values ?? [:])
                                load()
                                model.preferencesChanged()
                                result =
                                    names.isEmpty
                                    ? "No settings found." : "Imported " + names.joined(separator: ", ")
                            }
                        }
                        Button("Forget Databases…") { forget(false) }
                        Button("Reset All…") { forget(true) }
                    }
                }.frame(maxWidth: .infinity, alignment: .leading).padding(.trailing, 10).padding(.vertical, 4)
            }.frame(height: min(495, (NSScreen.main?.visibleFrame.height ?? 800) - 220))
            Divider()
            HStack {
                if importing || model.resetting { ProgressView().controlSize(.small) }
                if let result {
                    Text(result).font(.caption).foregroundStyle(.secondary).fixedSize(
                        horizontal: false, vertical: true)
                }
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(22).frame(width: 510).background(Color(nsColor: .windowBackgroundColor))
        .disabled(importing || model.resetting)
        .onExitCommand { if !model.resetting && !importing { dismiss() } }
        .onChange(of: counts) {
            model.preferences.counts = $0
            model.objectWillChange.send()
        }
        .onChange(of: theme) {
            model.preferences.theme = $0
            model.preferencesChanged()
        }
        .onChange(of: depth) {
            model.preferences.backupDepth = $0
            model.preferencesChanged()
        }
        .onAppear(perform: load)
        .onChange(of: autoLock) { value in
            model.preferences.autoLockMinutes = value
            model.preferencesChanged()
        }
        .onChange(of: focus) { model.preferences.lockOnFocusLoss = $0 }
        .onChange(of: system) { model.preferences.lockOnSystemLock = $0 }
        .onChange(of: clipboard) { model.preferences.clipboardSeconds = $0 }
        .onChange(of: siteIcons) { model.preferences.downloadSiteIcons = $0 }
        .onChange(of: updates) { model.updates?.automatic = $0 }
    }

    private func forget(_ reset: Bool) {
        guard model.afterSave.isEmpty, model.interactions == 0, !model.opening else {
            result = "Wait for the current operation to finish, then try again."
            return
        }
        let detail =
            "Remove saved Touch ID passwords, key file links, collapsed groups and the last opened file for every database. Databases, key files, backups and recovery notices will stay in place."
        guard
            model.ask(
                reset ? "Reset all settings?" : "Forget all databases?",
                reset ? detail + " All preferences will return to their defaults." : detail,
                reset ? "Reset All" : "Forget", destructive: true)
        else { return }
        Task {
            let removed = await model.forgetSavedData(reset: reset)
            load()
            result =
                removed
                ? "Saved database data removed."
                : "Could not finish cleanup. Check Keychain access and try again."
        }
    }

    private func load() {
        theme = model.preferences.theme
        depth = model.preferences.backupDepth
        counts = model.preferences.counts
        autoLock = model.preferences.autoLockMinutes
        focus = model.preferences.lockOnFocusLoss
        system = model.preferences.lockOnSystemLock
        clipboard = model.preferences.clipboardSeconds
        siteIcons = model.preferences.downloadSiteIcons
        updates = model.updates?.automatic ?? false
    }
}
