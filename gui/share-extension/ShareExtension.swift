// Lanslice's entry in the macOS Share menu.
//
// The extension shows nothing and never reads file contents: it collects the
// shared file URLs and opens them with the Lanslice app that contains it, which
// stages them in Send files. Nothing is sent until a device is chosen there.

import AppKit
import UniformTypeIdentifiers

@objc(ShareExtension)
final class ShareExtension: NSViewController {
    private var started = false

    // macOS requires a view controller here, even with nothing to show.
    override func loadView() {
        view = NSView(frame: NSRect(x: 0, y: 0, width: 1, height: 1))
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        guard !started, let context = extensionContext else { return }
        started = true
        handOver(context)
    }

    private func handOver(_ context: NSExtensionContext) {
        let providers = context.inputItems
            .compactMap { $0 as? NSExtensionItem }
            .flatMap { $0.attachments ?? [] }
            .filter { $0.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) }

        Task { @MainActor in
            var urls: [URL] = []
            for provider in providers {
                if let url = await Self.fileURL(from: provider), !urls.contains(url) {
                    urls.append(url)
                }
            }
            do {
                guard !urls.isEmpty else { throw CocoaError(.fileNoSuchFile) }
                try await Self.open(urls)
                context.completeRequest(returningItems: nil)
            } catch {
                NSLog("Lanslice share failed: %@", error.localizedDescription)
                context.cancelRequest(withError: error)
            }
        }
    }

    private static func fileURL(from provider: NSItemProvider) async -> URL? {
        await withCheckedContinuation { done in
            _ = provider.loadObject(ofClass: URL.self) { url, _ in
                done.resume(returning: url.flatMap { $0.isFileURL ? $0 : nil })
            }
        }
    }

    /// Lanslice.app/Contents/PlugIns/LansliceShare.appex -> Lanslice.app
    private static var containingApp: URL {
        Bundle.main.bundleURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func open(_ urls: [URL]) async throws {
        let options = NSWorkspace.OpenConfiguration()
        options.activates = true
        options.addsToRecentItems = false
        _ = try await NSWorkspace.shared.open(
            urls, withApplicationAt: containingApp, configuration: options)
    }
}
