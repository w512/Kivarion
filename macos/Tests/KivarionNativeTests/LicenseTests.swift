import AppKit
import XCTest

@testable import KivarionNative

@MainActor
final class LicenseTests: XCTestCase {
    func testListMatchesTheGenerator() throws {
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent("licenses-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: file) }
        // Two versions of one crate are separate rows.
        try Data(
            """
            [{"name": "winnow", "version": "0.7.15", "license": "MIT", "url": "https://example.com/a", "text": "A"},
             {"name": "winnow", "version": "1.0.5", "license": "MIT", "url": "https://example.com/b", "text": "B"}]
            """.utf8
        ).write(to: file)
        let list = try Component.load(file)
        XCTAssertEqual(list.map(\.text), ["A", "B"])
        XCTAssertEqual(Set(list.map(\.id)).count, 2)
        XCTAssertTrue(AboutText.credits.string.contains("GNU General Public License"))
    }

    /// ⌘W in the licenses window must not hide the database window.
    func testCloseCommandActsOnTheLicensesWindow() throws {
        let app = NSApplication.shared
        let previousMenu = app.mainMenu
        let previousWindows = app.windowsMenu
        let delegate = NativeApplication()
        defer {
            delegate.licenses?.orderOut(nil)
            delegate.window?.orderOut(nil)
            delegate.stopWatching()
            app.mainMenu = previousMenu
            app.windowsMenu = previousWindows
        }
        delegate.applicationDidFinishLaunching(
            Notification(name: NSApplication.didFinishLaunchingNotification))
        let main = try XCTUnwrap(delegate.window)
        delegate.showLicenses()
        let licenses = try XCTUnwrap(delegate.licenses)
        XCTAssertTrue(licenses.isVisible)
        XCTAssertTrue(delegate.auxiliary(licenses) === licenses)
        XCTAssertNil(delegate.auxiliary(main))
        XCTAssertNil(delegate.auxiliary(nil))
        delegate.auxiliary(licenses)?.performClose(nil)
        XCTAssertFalse(licenses.isVisible)
        XCTAssertTrue(main.isVisible)
    }
}
