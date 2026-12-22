import Foundation
import SwiftUI

/// The order of the entry list, one for the whole app as in Kivarion 1.8.
struct EntryOrder: Equatable, Sendable {
    enum Field: String, CaseIterable, Sendable {
        case title, created, modified

        var name: String {
            switch self {
            case .title: return "Title"
            case .created: return "Date Added"
            case .modified: return "Date Modified"
            }
        }
    }

    private(set) var field = Field.title
    var descending = false

    init(field: Field = .title, descending: Bool = false) {
        self.field = field
        self.descending = descending
    }

    /// Titles start from A, dates from the newest. Another date keeps the
    /// direction already chosen.
    mutating func select(_ next: Field) {
        if (next == .title) != (field == .title) { descending = next != .title }
        field = next
    }

    func directionName(descending: Bool) -> String {
        if field == .title { return descending ? "Z to A" : "A to Z" }
        return descending ? "Newest First" : "Oldest First"
    }

    /// Entries without a date count as the oldest. Equal dates fall back to
    /// the title, equal titles to the order in the file.
    func sorted(_ rows: [EntryRow]) -> [EntryRow] {
        func byTitle(_ a: Int, _ b: Int, reversed: Bool) -> Bool {
            switch rows[a].title.localizedStandardCompare(rows[b].title) {
            case .orderedSame: return a < b
            case .orderedAscending: return !reversed
            case .orderedDescending: return reversed
            }
        }
        let order: [Int]
        if field == .title {
            order = rows.indices.sorted { byTitle($0, $1, reversed: descending) }
        } else {
            let dates = rows.map { (field == .created ? $0.createdMs : $0.modifiedMs) ?? .min }
            order = rows.indices.sorted { a, b in
                if dates[a] != dates[b] { return (dates[a] < dates[b]) != descending }
                return byTitle(a, b, reversed: false)
            }
        }
        return order.map { rows[$0] }
    }
}

struct SortMenu: View {
    @ObservedObject var model: VaultModel

    var body: some View {
        Menu {
            Picker(
                "Sort By",
                selection: Binding(
                    get: { model.order.field },
                    set: { field in
                        var order = model.order
                        order.select(field)
                        model.order = order
                    })
            ) {
                ForEach(EntryOrder.Field.allCases, id: \.self) { Text($0.name).tag($0) }
            }.pickerStyle(.inline)
            Picker(
                "Order",
                selection: Binding(get: { model.order.descending }, set: { model.order.descending = $0 })
            ) {
                ForEach([false, true], id: \.self) {
                    Text(model.order.directionName(descending: $0)).tag($0)
                }
            }.pickerStyle(.inline)
        } label: {
            Image(systemName: "arrow.up.arrow.down")
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .accessibilityLabel("Sort entries")
        .accessibilityValue(
            model.order.field.name + ", " + model.order.directionName(descending: model.order.descending)
        )
        .help("Sort entries")
    }
}
