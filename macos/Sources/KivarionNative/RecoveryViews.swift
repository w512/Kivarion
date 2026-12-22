import AppKit
import SwiftUI

struct SaveBadge: View {
    @ObservedObject var model: VaultModel
    let info: VaultInfo
    var icon: String {
        if info.canConvert { return "arrow.up.doc" }
        if info.readOnly { return "eye" }
        switch model.status?.state {
        case .saved?: return model.status?.autosave == true ? "checkmark.circle" : "memorychip"
        case .saving?, .reloading?: return "arrow.triangle.2.circlepath"
        case .failed?: return "exclamationmark.triangle"
        case .conflict?: return "arrow.triangle.branch"
        default: return "pencil"
        }
    }
    var body: some View {
        Label(model.saveLabel, systemImage: icon)
            .font(.caption)
            .foregroundStyle(model.status?.problem == nil ? Color.secondary : Color.red)
            .padding(.horizontal, 8).padding(.vertical, 4).background(.quaternary, in: Capsule())
            .accessibilityLabel("Save status: \(model.saveLabel)")
            .help(info.canConvert ? "The first change converts this file to KDBX 4.1 and keeps a backup" : "")
    }
}

/// Failed and conflicting writes stay visible until the user picks a way out.
struct SaveProblemBanner: View {
    @ObservedObject var model: VaultModel
    var body: some View {
        if let status = model.status, let text = model.problemText {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: status.state == .conflict ? "arrow.triangle.branch" : "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                VStack(alignment: .leading, spacing: 4) {
                    Text(text).fixedSize(horizontal: false, vertical: true)
                    if status.credentialsPending {
                        Text("The new password or key file is not in the file yet. The file still opens with the previous one.")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
                Spacer()
                if status.state == .failed { Button("Retry") { model.retrySave() } }
                Button("Save Copy…") { model.chooseCopy() }
                Button("Reload from Disk…") { Task { await model.reloadFromDisk() } }
                if status.state == .conflict {
                    Button("Overwrite…") { model.overwriteFile() }
                }
            }
            .padding(12).background(Color.orange.opacity(0.12))
            .disabled(model.busy != nil || model.saving)
        }
    }
}

private func formatted(_ backup: BackupFile) -> String {
    let size = ByteCountFormatter.string(fromByteCount: Int64(clamping: backup.size), countStyle: .file)
    guard let ms = backup.modifiedMs else { return size }
    let date = Date(timeIntervalSince1970: Double(ms) / 1000)
    return date.formatted(date: .abbreviated, time: .standard) + " · " + size
}

struct RestoreView: View {
    @ObservedObject var model: VaultModel
    @Environment(\.dismiss) var dismiss
    @State private var backups: [BackupFile] = []
    @State private var selected: String?
    @State private var password = ""
    @State private var keyFile: URL?
    @State private var message: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Restore Backup").font(.title2.bold())
            Text("Backups are copies of this file made before each save, newest first.")
                .foregroundStyle(.secondary)
            if backups.isEmpty {
                Text("No backups of this file yet.").foregroundStyle(.secondary).padding(.vertical, 20)
            } else {
                List(backups, id: \.path, selection: $selected) { backup in
                    VStack(alignment: .leading) {
                        Text(URL(fileURLWithPath: backup.path).lastPathComponent)
                        Text(formatted(backup)).font(.caption).foregroundStyle(.secondary)
                    }
                }.frame(height: 180)
            }
            DisclosureGroup("Different credentials") {
                SecretField(model: model, id: "backup", title: "Backup password", text: $password)
                Button(keyFile?.lastPathComponent ?? "Choose key file…") {
                    let panel = NSOpenPanel()
                    panel.allowsMultipleSelection = false
                    if panel.runModal() == .OK { keyFile = panel.url }
                }.buttonStyle(.link)
            }
            if let message { Text(message).foregroundStyle(.red) }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Restore…") {
                    guard let backup = backups.first(where: { $0.path == selected }) else { return }
                    Task {
                        let error = await model.restore(
                            backup, password: password.isEmpty ? nil : password, keyFile: keyFile)
                        password = ""
                        if let error { message = error } else { dismiss() }
                    }
                }.keyboardShortcut(.defaultAction).disabled(selected == nil || model.busy != nil)
            }
        }.padding(24).frame(width: 470)
            .onAppear {
                backups = model.listBackups()
                selected = backups.first?.path
            }
            .onDisappear { password = "" }
    }
}

struct KeyChangeView: View {
    @ObservedObject var model: VaultModel
    @Environment(\.dismiss) var dismiss
    @State private var current = ""
    @State private var currentKey: URL?
    @State private var password = ""
    @State private var confirmation = ""
    @State private var keyMode = 0
    @State private var newKey: URL?
    @State private var message: String?

    private func pick(_ assign: (URL?) -> Void) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK { assign(panel.url) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Change Master Key").font(.title2.bold())
            Text("The whole key is replaced when the file is saved. Until then the file opens with the current key.")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Form {
                LabeledContent("Current password") {
                    SecretField(model: model, id: "key.current", title: "Current password", text: $current)
                        .labelsHidden()
                }
                Button(currentKey?.lastPathComponent ?? "Current key file (if any)…") { pick { currentKey = $0 } }
                    .buttonStyle(.link)
                Divider()
                LabeledContent("New password (blank keeps it)") {
                    SecretField(model: model, id: "key.new", title: "New password", text: $password).labelsHidden()
                }
                LabeledContent("Confirm new password") {
                    SecretField(
                        model: model, id: "key.new", title: "Confirm new password", text: $confirmation,
                        button: false
                    ).labelsHidden()
                }
                Picker("Key file", selection: $keyMode) {
                    Text("Keep").tag(0)
                    Text("Remove").tag(1)
                    Text("Replace").tag(2)
                }.pickerStyle(.segmented)
                if keyMode == 2 {
                    Button(newKey?.lastPathComponent ?? "Choose new key file…") { pick { newKey = $0 } }
                        .buttonStyle(.link)
                }
            }
            if !confirmation.isEmpty && password != confirmation {
                Text("Passwords do not match.").foregroundStyle(.red)
            }
            if let message { Text(message).foregroundStyle(.red) }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Change") {
                    let change: KeyFileChange
                    switch keyMode {
                    case 1: change = .remove
                    case 2:
                        guard let newKey else { return }
                        change = .replace(path: newKey.path)
                    default: change = .keep
                    }
                    Task {
                        let error = await model.changeKey(
                            currentPassword: current.isEmpty ? nil : current, currentKey: currentKey,
                            newPassword: password.isEmpty ? nil : password, keyFile: change)
                        if let error { message = error } else { dismiss() }
                    }
                }.keyboardShortcut(.defaultAction)
                    .disabled(password != confirmation || (keyMode == 2 && newKey == nil) || model.busy != nil)
            }
        }.padding(24).frame(width: 440)
            .onDisappear {
                current = ""
                password = ""
                confirmation = ""
            }
    }
}
