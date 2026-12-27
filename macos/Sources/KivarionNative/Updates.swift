import KivarionUpdater

/// Checks for new versions. Missing in tests and `swift run`.
@MainActor
protocol Updates: AnyObject {
    var automatic: Bool { get set }
    func check()
}

extension KivarionUpdater: Updates {}

extension NativeApplication {
    /// Whether macOS lets this signed copy load its updater.
    public static func canUpdate() -> Bool { KivarionUpdater.loadSparkle() }

    func startUpdates() {
        guard model.updates == nil else { return }
        var updater: KivarionUpdater?
        updater = KivarionUpdater.start { [weak self] in
            // Sparkle is still inside its own callback here.
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.quitForUpdate { updater?.finishQuit($0) }
            }
        }
        model.updates = updater
    }

    /// The same steps as Quit: the queue is written, or the person decides
    /// what happens to the changes. Otherwise nothing is installed.
    func quitForUpdate(_ done: @escaping (Bool) -> Void) {
        guard !dialogActive else {
            model.error = "The update was not installed. Close the open dialog, then check for updates again."
            return done(false)
        }
        if model.dirty || model.draft != nil { show() }
        model.requestExit(.quit, done: done)
    }

    @objc func checkForUpdates() { model.updates?.check() }
}
