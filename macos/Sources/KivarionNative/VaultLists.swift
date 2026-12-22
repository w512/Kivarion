import AppKit
import SwiftUI

/// The only column fills the list. AppKit resizes it with the table by the
/// change in width alone, and a column that missed the first change stays
/// narrow, which cuts every title.
@MainActor private func fitColumn(_ table: NSTableView) {
    guard let column = table.tableColumns.last else { return }
    let before = column.width
    table.sizeLastColumnToFit()
    if column.width != before { table.needsDisplay = true }
}

private final class ListTable: NSTableView {
    /// The mouse button is down. The new selection is reported only once it
    /// is up, and an update before that would put the old one back.
    private(set) var pressed = false
    var released: (() -> Void)?

    override func mouseDown(with event: NSEvent) {
        pressed = true
        super.mouseDown(with: event)
        pressed = false
        released?()
    }

    /// Esc clears the selection, as a click below the rows does.
    override func keyDown(with event: NSEvent) {
        let modifiers = event.modifierFlags.intersection([.command, .option, .control, .shift])
        if event.keyCode == 53, modifiers.isEmpty, selectedRow >= 0 {
            deselectAll(nil)
        } else {
            super.keyDown(with: event)
        }
    }
    override func layout() {
        fitColumn(self)
        super.layout()
    }
}

private final class TreeTable: NSOutlineView {
    override func layout() {
        fitColumn(self)
        super.layout()
    }
}

private func scroller(_ table: NSTableView) -> NSScrollView {
    let scroll = NSScrollView()
    scroll.drawsBackground = false
    scroll.hasVerticalScroller = true
    let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("main"))
    column.resizingMask = .autoresizingMask
    table.addTableColumn(column)
    table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
    table.headerView = nil
    table.allowsEmptySelection = false
    table.backgroundColor = .clear
    table.intercellSpacing = NSSize(width: 0, height: 2)
    scroll.documentView = table
    return scroll
}

private final class VaultCell: NSTableCellView {
    let title = NSTextField(labelWithString: "")
    let secondary = NSTextField(labelWithString: "")
    let symbol = NSImageView()

    init(entry: Bool) {
        super.init(frame: .zero)
        identifier = NSUserInterfaceItemIdentifier("cell")
        title.font = .systemFont(ofSize: 13, weight: entry ? .medium : .regular)
        secondary.font = .systemFont(ofSize: 11)
        secondary.textColor = .secondaryLabelColor
        for label in [title, secondary] {
            label.lineBreakMode = .byTruncatingTail
            label.maximumNumberOfLines = 1
            label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        let labels = NSStackView(views: [title, secondary])
        labels.orientation = entry ? .vertical : .horizontal
        labels.alignment = entry ? .leading : .centerY
        labels.spacing = entry ? 2 : 5
        if !entry {
            title.setContentHuggingPriority(.defaultLow, for: .horizontal)
            secondary.setContentHuggingPriority(.required, for: .horizontal)
            secondary.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        let stack = NSStackView(views: [symbol, labels])
        stack.spacing = 9
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 4),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -5),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            symbol.widthAnchor.constraint(equalToConstant: entry ? 30 : 17),
            symbol.heightAnchor.constraint(equalToConstant: entry ? 30 : 17),
        ])
        if entry {
            symbol.wantsLayer = true
            symbol.layer?.cornerRadius = 8
        }
        textField = title
        imageView = symbol
    }
    required init?(coder: NSCoder) { fatalError() }

    func render(
        _ name: String, _ subtitle: String, _ icon: String, color: NSColor, entry: Bool, image: NSImage? = nil
    ) {
        setAccessibilityLabel(subtitle.isEmpty ? name : name + ", " + subtitle)
        title.stringValue = name
        secondary.stringValue = subtitle
        symbol.image = image ?? NSImage(systemSymbolName: icon, accessibilityDescription: nil)
        symbol.imageScaling = image == nil ? .scaleProportionallyDown : .scaleProportionallyUpOrDown
        symbol.contentTintColor = color
        if entry {
            symbol.layer?.backgroundColor = image == nil ? color.withAlphaComponent(0.13).cgColor : .clear
        }
    }
}

struct GroupOutline: NSViewRepresentable {
    var counts: Bool { model.preferences.counts }
    @ObservedObject var model: VaultModel
    func makeCoordinator() -> Coordinator { Coordinator(model) }
    func makeNSView(context: Context) -> NSScrollView {
        let view = TreeTable()
        let scroll = scroller(view)
        view.setAccessibilityLabel("Groups")
        view.outlineTableColumn = view.tableColumns[0]
        view.style = .inset
        view.rowHeight = 30
        view.indentationPerLevel = 12
        view.dataSource = context.coordinator
        view.delegate = context.coordinator
        view.target = context.coordinator
        view.action = #selector(Coordinator.clicked(_:))
        context.coordinator.counts = counts
        context.coordinator.icons = model.iconImages.count
        context.coordinator.syncing = true
        view.reloadData()
        view.expandItem(nil, expandChildren: true)
        context.coordinator.restore(view)
        context.coordinator.sync(view)
        context.coordinator.syncing = false
        return scroll
    }
    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? NSOutlineView else { return }
        if context.coordinator.counts != counts
            || (context.coordinator.icons != model.iconImages.count && context.coordinator.customIcons)
        {
            context.coordinator.counts = counts
            context.coordinator.icons = model.iconImages.count
            context.coordinator.syncing = true
            view.reloadData()
            context.coordinator.syncing = false
        }
        context.coordinator.sync(view)
    }
    final class Node: NSObject {
        let group: GroupRow?
        var children: [Node] = []
        init(_ group: GroupRow?) { self.group = group }
    }
    @MainActor final class Coordinator: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
        let model: VaultModel
        var counts = true
        /// Images loaded when the tree was last drawn.
        var icons = 0
        var customIcons: Bool { nodes.values.contains { $0.group?.customIcon != nil } }
        var roots = [Node(nil)]
        var nodes: [String: Node] = [:]
        let file: URL?
        func restore(_ view: NSOutlineView) {
            guard model.info != nil, !nodes.isEmpty, file == model.file else { return }
            let saved = model.preferences.collapsed(file)
            let live = saved.intersection(nodes.keys)
            if live != saved { model.preferences.setCollapsed(live, for: file) }
            for group in model.groups.reversed() where live.contains(group.id) {
                if let node = nodes[group.id] { view.collapseItem(node) }
            }
        }
        private func remember(_ notification: Notification, collapsed: Bool) {
            guard !syncing, file == model.file, model.info != nil,
                let node = notification.userInfo?["NSObject"] as? Node,
                let id = node.group?.id
            else { return }
            var saved = model.preferences.collapsed(file)
            if collapsed { saved.insert(id) } else { saved.remove(id) }
            model.preferences.setCollapsed(saved, for: file)
        }
        func outlineViewItemDidCollapse(_ notification: Notification) {
            remember(notification, collapsed: true)
        }
        func outlineViewItemDidExpand(_ notification: Notification) { remember(notification, collapsed: false) }
        var syncing = false
        init(_ model: VaultModel) {
            self.model = model
            file = model.file
            super.init()
            for group in model.groups {
                let item = Node(group)
                nodes[group.id] = item
                if let parent = group.parentId, let node = nodes[parent] {
                    node.children.append(item)
                } else {
                    roots.append(item)
                }
            }
        }
        func sync(_ view: NSOutlineView) {
            let item = model.groupID.flatMap { nodes[$0] } ?? roots[0]
            if view.row(forItem: item) < 0 {
                var parent = item.group?.parentId
                var ancestors = [Node]()
                while let id = parent, let node = nodes[id] {
                    ancestors.append(node)
                    parent = node.group?.parentId
                }
                for node in ancestors.reversed() { view.expandItem(node) }
            }
            let index = view.row(forItem: item)
            if index >= 0 && index != view.selectedRow {
                syncing = true
                view.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
                syncing = false
            }
        }
        func outlineView(_ view: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
            (item as? Node)?.children.count ?? roots.count
        }
        func outlineView(_ view: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
            ((item as? Node)?.children ?? roots)[index]
        }
        func outlineView(_ view: NSOutlineView, isItemExpandable item: Any) -> Bool {
            (item as? Node)?.children.isEmpty == false
        }
        func outlineView(_ view: NSOutlineView, viewFor column: NSTableColumn?, item: Any) -> NSView? {
            let group = (item as? Node)?.group
            let cell =
                view.makeView(withIdentifier: .init("cell"), owner: nil) as? VaultCell
                ?? VaultCell(entry: false)
            let icon = group == nil ? "square.grid.2x2" : (group?.recycleBin == true ? "trash" : "folder")
            cell.render(
                group?.name ?? "All Entries", counts ? group.map { String($0.count) } ?? "" : "", icon,
                color: .controlAccentColor, entry: false, image: group?.customIcon.flatMap(model.iconImage))
            return cell
        }
        @objc func clicked(_ view: NSOutlineView) {
            guard view.clickedRow >= 0, let node = view.item(atRow: view.clickedRow) as? Node else { return }
            if !model.query.isEmpty && node.group?.id == model.groupID { model.selectGroup(node.group?.id) }
        }
        func outlineViewSelectionDidChange(_ notification: Notification) {
            guard !syncing, let view = notification.object as? NSOutlineView,
                let node = view.item(atRow: view.selectedRow) as? Node
            else { return }
            model.selectGroup(node.group?.id)
        }
    }
}

struct EntriesTable: NSViewRepresentable {
    @ObservedObject var model: VaultModel
    func makeCoordinator() -> Coordinator { Coordinator(model) }
    func makeNSView(context: Context) -> NSScrollView {
        let table = ListTable()
        let scroll = scroller(table)
        table.setAccessibilityLabel("Entries")
        table.allowsEmptySelection = true
        table.style = .inset
        table.rowHeight = 51
        table.released = { [weak table, weak coordinator = context.coordinator] in
            if let table { coordinator?.update(table) }
        }
        table.dataSource = context.coordinator
        table.delegate = context.coordinator
        return scroll
    }
    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let table = scroll.documentView as? NSTableView else { return }
        context.coordinator.update(table)
    }
    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        let model: VaultModel
        var rows: [EntryRow] = []
        var icons = 0
        var syncing = false
        init(_ model: VaultModel) { self.model = model }
        func update(_ table: NSTableView) {
            if (table as? ListTable)?.pressed == true { return }
            syncing = true
            defer { syncing = false }
            if rows != model.rows || icons != model.iconImages.count {
                rows = model.rows
                icons = model.iconImages.count
                table.reloadData()
            }
            if model.entryID == nil {
                table.deselectAll(nil)
                return
            }
            if let id = model.entryID, rows.indices.contains(table.selectedRow),
                rows[table.selectedRow].id == id
            {
                return
            }
            if let index = rows.firstIndex(where: { $0.id == model.entryID }) {
                table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
                DispatchQueue.main.async { [weak table] in
                    guard let table, table.selectedRow == index, index < table.numberOfRows else { return }
                    table.scrollRowToVisible(index)
                }
            }
        }
        func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
        func tableView(_ table: NSTableView, viewFor column: NSTableColumn?, row index: Int) -> NSView? {
            let item = rows[index]
            let cell =
                table.makeView(withIdentifier: .init("cell"), owner: nil) as? VaultCell
                ?? VaultCell(entry: true)
            cell.render(
                item.title.isEmpty ? "Untitled" : item.title,
                item.username.isEmpty ? "—" : item.username, StandardIcons.symbol(item.icon),
                color: .systemTeal,
                entry: true, image: item.customIcon.flatMap(model.iconImage))
            return cell
        }
        func tableViewSelectionDidChange(_ notification: Notification) {
            guard !syncing, let table = notification.object as? NSTableView, rows == model.rows else { return }
            if rows.indices.contains(table.selectedRow) {
                model.selectEntry(rows[table.selectedRow].id)
            } else if model.entryID != nil {
                model.selectEntry(nil)
                // Refused, by an unsaved draft for one: show the entry again.
                // After a click, `released` does it.
                if model.entryID != nil { update(table) }
            }
        }
    }
}
