import XCTest

@testable import KivarionNative

@MainActor
final class EntryOrderTests: XCTestCase {
    private func row(_ title: String, _ created: Int64? = nil, _ modified: Int64? = nil) -> EntryRow {
        EntryRow(
            id: UUID().uuidString, groupId: "g", title: title, username: "", icon: 0, customIcon: nil,
            createdMs: created, modifiedMs: modified)
    }

    func testTitlesDatesAndTies() {
        let rows = [
            row("Test 10", 3, 1), row("test 2", 1, 3), row("Яндекс", 2, 2), row("Test 2", nil, 2),
            row("Банк", 2, nil),
        ]
        func titles(_ field: EntryOrder.Field, _ descending: Bool) -> [String] {
            EntryOrder(field: field, descending: descending).sorted(rows).map(\.title)
        }
        // Numbers by value, letters without case, equal titles in file order.
        let up = titles(.title, false)
        XCTAssertLessThan(up.firstIndex(of: "Test 2")!, up.firstIndex(of: "Test 10")!)
        XCTAssertLessThan(up.firstIndex(of: "Банк")!, up.firstIndex(of: "Яндекс")!)
        XCTAssertEqual(titles(.title, true), up.reversed())
        // No date counts as the oldest; equal dates follow the title.
        XCTAssertEqual(titles(.created, false), ["Test 2", "test 2", "Банк", "Яндекс", "Test 10"])
        XCTAssertEqual(titles(.created, true), ["Test 10", "Банк", "Яндекс", "test 2", "Test 2"])
        XCTAssertEqual(titles(.modified, true), ["test 2", "Test 2", "Яндекс", "Test 10", "Банк"])
        let same = [row("Same"), row("Same")]
        XCTAssertEqual(EntryOrder(field: .title, descending: true).sorted(same), same)
    }

    func testDatesStartFromTheNewest() {
        var order = EntryOrder()
        order.select(.modified)
        XCTAssertTrue(order.descending)
        order.descending = false
        order.select(.created)
        XCTAssertFalse(order.descending)
        order.descending = true
        order.select(.title)
        XCTAssertFalse(order.descending)
    }

    func testReorderKeepsTheSelectionAndRevealedValue() async throws {
        let name = "kivarion.tests.order"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defaults.removePersistentDomain(forName: name)
        defer { defaults.removePersistentDomain(forName: name) }
        let model = VaultModel(preferences: Preferences(defaults: defaults))
        model.selectFile(
            URL(fileURLWithPath: #filePath).deletingLastPathComponent()
                .appendingPathComponent("../../../fixtures/SwiftLarge.kdbx").standardizedFileURL)
        model.password = "123"
        model.unlock()
        await model.openTask?.value
        await model.listTask?.value
        await model.detailTask?.value
        XCTAssertEqual(model.rows.map(\.title).prefix(3), ["Prototype card", "Test 1", "Test 2"])
        model.selectEntry(model.rows.first?.id)
        await model.detailTask?.value
        let selected = try XCTUnwrap(model.entryID)
        model.toggle("Password")
        await model.revealTask?.value
        XCTAssertNotNil(model.revealed)
        model.order.descending = true
        XCTAssertEqual(model.rows.first?.title, "Test 4999")
        XCTAssertEqual(model.entryID, selected)
        XCTAssertNotNil(model.revealed)
        // The order applies to search, and to a list that is still loading.
        model.search("Test 1")
        model.order.descending = false
        await model.listTask?.value
        XCTAssertEqual(model.rows.first?.title, "Test 1")
        XCTAssertEqual(Preferences(defaults: defaults).order, EntryOrder())
        model.lock()
    }
}
