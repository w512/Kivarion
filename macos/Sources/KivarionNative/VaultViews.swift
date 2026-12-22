import SwiftUI

struct NativeRoot: View {
    @ObservedObject var model: VaultModel
    var body: some View {
        Group {
            if model.covered {
                CoverView(text: model.busy ?? "Locking…")
            } else if let info = model.info {
                BrowserView(model: model, info: info).id(info.sessionId)
            } else {
                UnlockView(model: model)
            }
        }
        .frame(minWidth: 890, minHeight: 540)
        .sheet(isPresented: $model.showSettings) { SettingsView(model: model) }
        .background(Color(nsColor: .windowBackgroundColor))
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) {
            _ in
            model.conceal()
        }
    }
}

private struct UnlockView: View {
    @ObservedObject var model: VaultModel

    @FocusState private var passwordFocus: Bool

    var body: some View {
        ZStack {
            LinearGradient(
                colors: [
                    Color.accentColor.opacity(0.10), Color(nsColor: .windowBackgroundColor),
                    Color.teal.opacity(0.08),
                ], startPoint: .topLeading, endPoint: .bottomTrailing)
            VStack(spacing: 18) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 82, height: 82)
                VStack(spacing: 6) {
                    Text("Kivarion").font(.system(size: 28, weight: .semibold))
                    Text(model.file == nil ? "Open a KeePass database" : "Unlock your database")
                        .foregroundStyle(.secondary)
                }
                VStack(spacing: 14) {
                    if let file = model.file {
                        HStack {
                            Image(systemName: "lock.doc.fill").foregroundStyle(Color.accentColor)
                            Text(file.lastPathComponent).fontWeight(.medium).lineLimit(1).truncationMode(
                                .middle)
                            Spacer()
                            Button("Change…") { model.chooseFile() }.buttonStyle(.link)
                        }
                        .help(file.path)
                        SecureField("Master password", text: $model.password)
                            .textFieldStyle(.roundedBorder).controlSize(.large)
                            .focused($passwordFocus).onSubmit { model.unlock() }
                            .onAppear { passwordFocus = true }
                            .onChange(of: file) { _ in passwordFocus = true }
                        HStack {
                            Button {
                                model.chooseFile(key: true)
                            } label: {
                                Label(
                                    model.keyFile?.lastPathComponent ?? "Choose key file…", systemImage: "key"
                                )
                                .lineLimit(1).truncationMode(.middle)
                            }.buttonStyle(.link)
                            Spacer()
                            if model.keyFile != nil {
                                Button {
                                    model.keyFile = nil
                                } label: {
                                    Image(systemName: "xmark.circle.fill")
                                }
                                .buttonStyle(.plain).accessibilityLabel("Remove key file").help("Remove key file")
                            } else {
                                Text("Optional").foregroundStyle(.secondary)
                            }
                        }
                    }
                }.disabled(model.opening)
                if model.file != nil && model.touchIDAvailable {
                    Toggle("Unlock with Touch ID next time", isOn: $model.touchIDEnabled)
                        .disabled(model.opening)
                }
                if let error = model.error {
                    Text(error).foregroundStyle(.red).multilineTextAlignment(.center).fixedSize(
                        horizontal: false, vertical: true)
                }
                if let notice = model.notice {
                    Text(model.noticeText(notice)).font(.caption).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Dismiss") { model.dismissNotice() }.buttonStyle(.link)
                }
                if model.opening {
                    HStack {
                        ProgressView().controlSize(.small)
                        Text("Unlocking…")
                        Spacer()
                        Button("Cancel") { model.lock() }.keyboardShortcut(.cancelAction)
                    }
                } else {
                    Button {
                        if model.file == nil { model.chooseFile() } else { model.unlock() }
                    } label: {
                        Label(
                            model.file == nil ? "Open Database…" : "Unlock",
                            systemImage: model.file == nil ? "folder" : "lock.open"
                        ).frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.borderedProminent).controlSize(.large).keyboardShortcut(.defaultAction)
                    if model.file != nil && model.touchIDEnabled {
                        Button {
                            model.unlockWithTouchID()
                        } label: {
                            Label("Unlock with Touch ID", systemImage: "touchid").frame(maxWidth: .infinity)
                        }.controlSize(.large)
                    }
                    Button("New Database…") {
                        model.selectFile(nil)
                        model.creating = true
                    }.buttonStyle(.link)
                        .sheet(isPresented: $model.creating) { NewVaultView(model: model) }
                }
                Label("KDBX 4.1 files save automatically", systemImage: "arrow.triangle.2.circlepath")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .frame(width: 336).padding(32)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 20))
            .overlay(RoundedRectangle(cornerRadius: 20).stroke(.quaternary))
            .shadow(color: .black.opacity(0.07), radius: 22, y: 10)
        }
    }
}

private struct BrowserView: View {
    @ObservedObject var model: VaultModel
    let info: VaultInfo
    @FocusState private var searching: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 14) {
                Image(systemName: "lock.open.fill").foregroundStyle(.teal)
                Text(model.file?.lastPathComponent ?? model.newName).fontWeight(.semibold).lineLimit(1)
                SaveBadge(model: model, info: info)
                Spacer()
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("Search all entries", text: Binding(get: { model.query }, set: model.search))
                        .textFieldStyle(.plain).focused($searching)
                        .onChange(of: model.focusSearch) { _ in searching = true }
                        .onExitCommand {
                            model.search("")
                            searching = false
                        }
                    if !model.query.isEmpty {
                        Button {
                            model.search("")
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                        }
                        .buttonStyle(.plain).accessibilityLabel("Clear search").help("Clear search")
                    } else {
                        Text("⌘F").font(.caption).foregroundStyle(.secondary)
                    }
                }.padding(7).frame(width: 255).background(.quaternary, in: RoundedRectangle(cornerRadius: 7))
                if info.canCopy {
                    Button(info.readOnly ? "Create 4.1 Copy…" : "Save Copy…") { model.chooseCopy() }
                }
                Button {
                    model.requestLock()
                } label: {
                    Label("Lock", systemImage: "lock")
                }.controlSize(.large)
            }.padding(.horizontal, 18).frame(height: 54)
            Divider()
            if model.offerUpgrade {
                HStack {
                    Text("KDBX 4.0 • Editing requires a 4.1 copy. Older clients may be incompatible.")
                    Spacer()
                    Button("Open Read-Only") { model.offerUpgrade = false }
                    Button("Create 4.1 Copy…") { model.chooseCopy() }.buttonStyle(.borderedProminent)
                }.padding(12).background(.quaternary)
            } else if info.readOnly && !info.canCopy {
                Text("This version or its extensions are supported for reading only.").padding(8)
            }
            if model.saving { ProgressView("Verifying copy…").controlSize(.small).padding(8) }
            if let busy = model.busy { ProgressView(busy).controlSize(.small).padding(8) }
            SaveProblemBanner(model: model)
            if let notice = model.notice { NoticeBanner(model: model, notice: notice) }
            if let error = model.error { Text(error).foregroundStyle(.red).padding(8) }
            NavigationSplitView {
                VStack(alignment: .leading, spacing: 0) {
                    HStack {
                        Text("Groups").font(.headline)
                        Spacer()
                        if model.editable {
                            Menu {
                                if !model.inside(model.parentID) {
                                    Button("New Group…") { model.promptGroup() }
                                }
                                if let group = model.currentGroup, !group.recycleBin {
                                    ObjectActions(
                                        model: model, id: group.id, isGroup: true, parent: group.parentId)
                                }
                            } label: {
                                Image(systemName: "ellipsis.circle")
                            }.menuStyle(.borderlessButton).fixedSize().accessibilityLabel("Group actions").help("Group actions")
                        }
                    }.padding(.horizontal, 16).frame(height: 43)
                    GroupOutline(model: model).id(model.groups).id(model.layoutRevision)
                    Divider()
                    HStack {
                        Text(info.format).font(.caption).foregroundStyle(.secondary)
                        Spacer()
                        Button {
                            model.settings()
                        } label: {
                            Image(systemName: "gearshape")
                        }.buttonStyle(.borderless).accessibilityLabel("Settings").help("Settings")
                    }.padding(13)
                }.rememberWidth(.groups, preferences:model.preferences)
                .navigationSplitViewColumnWidth(min: 170, ideal: model.preferences.width(.groups), max: 420)
            } content: {
                VStack(spacing: 0) {
                    HStack {
                        Text(model.groupName).font(.headline).lineLimit(1)
                        Spacer()
                        Text(String(model.rows.count)).monospacedDigit().foregroundStyle(.secondary)
                        SortMenu(model: model)
                        if model.editable && !model.inside(model.parentID) {
                            Menu {
                                Button("New Entry") { model.beginEntry() }
                                Button("New Credit Card") { model.beginCard() }
                            } label: {
                                Image(systemName: "plus")
                            } primaryAction: {
                                model.beginEntry()
                            }.menuStyle(.borderlessButton).fixedSize().accessibilityLabel("New Entry").help("New Entry")
                                .disabled(model.loading)
                        }
                    }.padding(.horizontal, 15).frame(height: 43)
                    Divider()
                    EntriesTable(model: model)
                        .overlay {
                            if model.loading {
                                ProgressView().controlSize(.small)
                            } else if model.rows.isEmpty {
                                Text(model.query.isEmpty ? "No entries" : "No results").foregroundStyle(
                                    .secondary)
                            }
                        }
                }.background(Color(nsColor: .textBackgroundColor)).rememberWidth(.entries,preferences:model.preferences)
                .navigationSplitViewColumnWidth(min: 215, ideal: model.preferences.width(.entries), max: 520)
            } detail: {
                if model.draft != nil {
                    EditorView(model: model)
                } else if let detail = model.detail {
                    DetailView(model: model, item: detail).id(detail.row.id)
                } else {
                    VStack(spacing: 12) {
                        Image(systemName: "key").font(.system(size: 32))
                        Text("Select an entry")
                    }.foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }.navigationSplitViewStyle(.balanced).id(model.layoutRevision)
        }.disabled(model.saving || model.busy != nil)
            .sheet(isPresented: $model.showRestore) { RestoreView(model: model) }
            .sheet(isPresented: $model.showKeyChange) { KeyChangeView(model: model) }
    }
}

extension View {
    /// Record divider drags only. Automatic compression in a small window
    /// should not replace the preferred widths.
    func rememberWidth(_ column:Preferences.Column,preferences:Preferences) -> some View {
        background(GeometryReader { proxy in
            Color.clear.onChange(of:proxy.size.width) { value in
                guard NSEvent.pressedMouseButtons & 1 != 0, NSApp.keyWindow?.inLiveResize != true else {return}
                preferences.resize(column,to:value)
            }
        })
    }
}
