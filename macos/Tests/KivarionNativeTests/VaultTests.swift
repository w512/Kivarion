import Foundation
import XCTest
import KivarionNative

final class VaultTests: XCTestCase {
    private func fixture(_ name: String = "TestDatabase") -> URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../fixtures/\(name).kdbx").standardizedFileURL
    }

    private func expect(_ error: VaultError, _ operation: () throws -> Void) {
        XCTAssertThrowsError(try operation()) { XCTAssertEqual($0 as? VaultError, error) }
    }

    func testReadAndRevoke() async throws {
        uniffiEnsureKivarionFfiInitialized()
        let reader = VaultReader()
        let info = try await reader.openVault(file: fixture(), password: "123")
        XCTAssertTrue(info.readOnly)
        XCTAssertEqual(info.format, "KDBX4.0")
        XCTAssertEqual(info.groupCount, 10)
        XCTAssertEqual(info.entryCount, 19)
        let groups = try reader.listGroups()
        XCTAssertEqual(groups.count, 10)
        XCTAssertEqual(groups.filter { $0.parentId == nil }.count, 1)
        var seen = Set<String>()
        var rows = [EntryRow]()
        for group in groups {
            if let parent = group.parentId { XCTAssertTrue(seen.contains(parent)) }
            XCTAssertTrue(seen.insert(group.id).inserted)
            let entries = try reader.listEntries(groupId: group.id)
            XCTAssertTrue(entries.allSatisfy { $0.groupId == group.id })
            XCTAssertTrue(try reader.listEntries(groupId: group.id, limit: 0).isEmpty)
            rows += entries
        }
        XCTAssertEqual(Set(rows.map(\.id)).count, 19)
        let first = try XCTUnwrap(rows.first)
        XCTAssertTrue(try reader.getEntry(entryId: first.id).row == first)
        expect(.NotFound) { _ = try reader.getEntry(entryId: "") }
        reader.lock()
        reader.lock()
        expect(.Closed) { _ = try reader.listGroups() }
        expect(.Closed) { _ = try reader.listEntries(groupId: first.groupId) }
        expect(.Closed) { _ = try reader.getEntry(entryId: first.id) }
        let other = VaultReader()
        let reopened = try await other.openVault(file: fixture(), password: "123")
        XCTAssertNotEqual(info.sessionId, reopened.sessionId)
        expect(.Closed) { _ = try reader.getEntry(entryId: first.id) }
        other.lock()
    }

    func testBinaryKeyUnicodeAndRedaction() async throws {
        let reader = VaultReader()
        let info = try await reader.openVault(file: fixture("SwiftPaired"), password: "123",
                                              keyFile: Data(repeating: 42, count: 32))
        XCTAssertEqual(info.format, "KDBX4.1")
        let group = try XCTUnwrap(reader.listGroups().first { $0.name == "Карты" })
        let row = try XCTUnwrap(reader.listEntries(groupId: group.id).first)
        XCTAssertTrue(row.username.isEmpty)
        let detail = try reader.getEntry(entryId: row.id)
        XCTAssertGreaterThanOrEqual(detail.maskedCount, 5)
        XCTAssertEqual(detail.attachmentCount, 1)
        XCTAssertEqual(detail.attachmentBytes, 3)
        XCTAssertEqual(String(reflecting: detail), "EntryDetail(redacted)")
        XCTAssertEqual(String(describing: row), "EntryRow(redacted)")
        XCTAssertEqual(String(describing: group), "GroupRow(redacted)")
        for value in ["test-🔑","4111111111111111","0123","007"] {
            XCTAssertFalse(String(reflecting: detail).contains("\"\(value)\""))
        }
        reader.lock()
    }

    func testLegacyReadOnlyAndSingleUse() throws {
        let session = VaultSession()
        let url = fixture("KeePassXC-2.7.12")
        let info = try session.openVault(path: url.path, password: "123", keyFile: nil)
        XCTAssertEqual(info.format, "KDBX3.1")
        XCTAssertTrue(info.readOnly)
        XCTAssertEqual(info.entryCount, 1)
        expect(.Busy) { _ = try session.openVault(path: url.path, password: "123", keyFile: nil) }
        session.lock()
        expect(.Cancelled) { _ = try session.openVault(path: url.path, password: "123", keyFile: nil) }
    }

    func testTypedErrors() throws {
        func check(_ error: VaultError, _ url: URL, password: String? = "123", key: Data? = nil) {
            let session = VaultSession()
            expect(error) { _ = try session.openVault(path: url.path, password: password, keyFile: key) }
            expect(.Closed) { _ = try session.listGroups() }
        }
        check(.Access, fixture("missing"))
        check(.Credentials, fixture("Kivarion-1.8.1"), password: "неверно")
        check(.Credentials, fixture(), password: nil)
        check(.Credentials, fixture("SwiftPaired"), key: Data())
        check(.Credentials, fixture("SwiftPaired"), key: Data(repeating: 0, count: 32))
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try Data(repeating: 0, count: 12).write(to: file)
        check(.Format, file)
        try Data().write(to: file)
        check(.Corrupt, file)
    }

    func testRepeatedRelease() throws {
        for _ in 0..<8 {
            weak var previous: VaultSession?
            try autoreleasepool {
                let session = VaultSession()
                previous = session
                _ = try session.openVault(path: fixture("Kivarion-1.8.1").path, password: "123", keyFile: nil)
                session.lock()
            }
            XCTAssertNil(previous)
        }
    }

    func testCancellation() async throws {
        let reader = VaultReader()
        let url = fixture()
        let task = Task {
            try await reader.openVault(file: url, password: "123")
        }
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("Cancelled open returned a session")
        } catch { XCTAssertEqual(error as? VaultError, .Cancelled) }
        expect(.Closed) { _ = try reader.listGroups() }
    }
}
