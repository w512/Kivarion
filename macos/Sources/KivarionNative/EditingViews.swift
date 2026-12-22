import AppKit
import SwiftUI

struct NewVaultView: View {
    @ObservedObject var model: VaultModel
    @Environment(\.dismiss) var dismiss
    @State private var name = "New Database"
    @State private var password = ""
    @State private var confirmation = ""
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("New KDBX 4.1 database").font(.title2.bold())
            Text("Your database stays in memory until you save it to a file.").foregroundStyle(.secondary)
            Form {
                TextField("Name", text: $name)
                LabeledContent("Master password") {
                    SecretField(model: model, id: "new", title: "Master password", text: $password).labelsHidden()
                }
                LabeledContent("Confirm password") {
                    SecretField(
                        model: model, id: "new", title: "Confirm password", text: $confirmation, button: false
                    ).labelsHidden()
                }
            }
            if !confirmation.isEmpty && password != confirmation {
                Text("Passwords do not match.").foregroundStyle(.red)
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Create") {
                    model.create(name, password: password)
                    dismiss()
                }.keyboardShortcut(.defaultAction).disabled(
                    password.isEmpty || password != confirmation
                        || name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }.padding(24).frame(width: 430).onDisappear {
            password = ""
            confirmation = ""
        }
    }
}

struct ObjectActions: View {
    @ObservedObject var model: VaultModel
    let id: String
    let isGroup: Bool
    let parent: String?
    var deleted: Bool { model.inside(isGroup ? id : parent) }
    var body: some View {
        if deleted {
            Button("Restore") { model.relocate(id, group: isGroup, action: .restore) }
        } else {
            if isGroup { Button("Rename Group…") { model.promptGroup(rename: true) } }
            if parent != nil {
                Menu("Move to") {
                    ForEach(
                        model.groups.filter { group in
                            group.id != parent && !model.inside(group.id)
                                && !(isGroup && model.inside(group.id, id))
                        }, id: \.id
                    ) { group in
                        Button(model.pathLabel(group)) {
                            model.relocate(id, group: isGroup, action: .move(target: group.id))
                        }
                    }
                }
            }
        }
        if parent != nil {
            Divider()
            let permanent = deleted || model.groups.first?.trashEnabled != true
            Button(permanent ? "Delete Permanently…" : "Move to Recycle Bin…", role: .destructive) {
                model.relocate(id, group: isGroup, action: permanent ? .permanent : .trash)
            }
        }
    }
}

extension VaultModel {
    func pathLabel(_ group: GroupRow) -> String {
        var parts = [group.name]
        var parent = group.parentId
        while let id = parent, let next = groups.first(where: { $0.id == id }) {
            parts.insert(next.name, at: 0)
            parent = next.parentId
        }
        return parts.joined(separator: " › ")
    }

    func promptGroup(rename: Bool = false) {
        guard let parent = parentID, resolveDraft(), allowEditing() else { return }
        let prompt = NSAlert()
        prompt.messageText = rename ? "Rename Group" : "New Group"
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 26))
        field.stringValue = rename ? currentGroup?.name ?? "" : ""
        field.placeholderString = "Group name"
        prompt.accessoryView = field
        prompt.window.initialFirstResponder = field
        prompt.addButton(withTitle: rename ? "Rename" : "Create")
        prompt.addButton(withTitle: "Cancel")
        guard prompt.runModal() == .alertFirstButtonReturn else { return }
        saveGroup(rename ? parent : nil, parent: parent, name: field.stringValue)
    }
}
