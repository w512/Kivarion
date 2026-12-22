import AppKit
import Quartz

/// Shows one decrypted attachment in Quick Look. The file lives in its own
/// private directory (written by Rust, `0700`/`0600`) and is removed when the
/// panel closes, when another preview replaces it and when the vault locks.
/// Previews left by a crash are removed at the next launch, except those of
/// another running copy of the app.
///
/// What this cannot control: Quick Look renders in system processes, which
/// may keep their own caches (thumbnails, rendered pages) outside this
/// directory. Those are the system's, protected by the user account only.
final class AttachmentPreview: NSObject, QLPreviewPanelDataSource, QLPreviewPanelDelegate {
    static let defaultRoot = FileManager.default.temporaryDirectory
        .appendingPathComponent("app.kivarion.native.preview-quicklook", isDirectory: true)
    let root: URL
    private(set) var file: URL?
    /// Presents the panel; tests replace it.
    var present: ((URL) -> Void)?
    private var observer: NSObjectProtocol?

    init(root: URL = AttachmentPreview.defaultRoot) {
        self.root = root
        super.init()
    }

    /// At launch: previews of processes that no longer run.
    func clearStale() {
        try? clearPreviews(root: root.path)
    }

    func show(_ file: URL) {
        close()
        self.file = file
        if let present { return present(file) }
        guard let panel = QLPreviewPanel.shared() else { return close() }
        panel.dataSource = self
        panel.delegate = self
        panel.reloadData()
        observer = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification, object: panel, queue: .main
        ) { [weak self] _ in self?.discard() }
        panel.makeKeyAndOrderFront(nil)
    }

    /// Hides the panel, if it shows this preview, and removes the file.
    func close() {
        if file != nil, present == nil, QLPreviewPanel.sharedPreviewPanelExists(),
            let panel = QLPreviewPanel.shared(), panel.dataSource === self
        {
            panel.orderOut(nil)
            panel.dataSource = nil
            panel.delegate = nil
        }
        discard()
    }

    private func discard() {
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        guard let file else { return }
        self.file = nil
        try? discardPreview(root: root.path, file: file.path)
    }

    func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int { file == nil ? 0 : 1 }

    func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> QLPreviewItem! {
        file as NSURL?
    }
}

/// Downloads a site's icon from icon.horse. Only the domain is sent; the
/// stream is cut off past the size of a custom icon, and the task is
/// cancelled when the vault locks.
struct FaviconLoader {
    static let endpoint = "https://icon.horse/icon/"
    static let limit = 256 * 1024
    var session: URLSession = .shared
    var timeout: TimeInterval = 8

    enum Failure: Error { case status, tooLarge, empty }

    func fetch(domain: String) async throws -> Data {
        guard let encoded = domain.addingPercentEncoding(withAllowedCharacters: .urlHostAllowed),
            let url = URL(string: Self.endpoint + encoded)
        else { throw URLError(.badURL) }
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: timeout)
        request.httpShouldHandleCookies = false
        let (bytes, response) = try await session.bytes(for: request)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            bytes.task.cancel()
            throw Failure.status
        }
        if response.expectedContentLength > Int64(Self.limit) {
            bytes.task.cancel()
            throw Failure.tooLarge
        }
        var data = Data()
        for try await byte in bytes {
            data.append(byte)
            if data.count > Self.limit {
                bytes.task.cancel()
                throw Failure.tooLarge
            }
        }
        guard !data.isEmpty else { throw Failure.empty }
        return data
    }
}
