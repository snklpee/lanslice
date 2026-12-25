// Lanslice's tile for Control Center (macOS 26 and later): a switch for Quick
// Share receiving.
//
// The extension is sandboxed and may only touch the `control` folder in
// Lanslice's support directory:
//   state    written by the app:  "on", "off" or "locked" (Read-only is on)
//   request  written here:        "on" or "off", taken and deleted by the app

import AppIntents
import AppKit
import SwiftUI
import WidgetKit

private let controlKind = "dev.lanslice.receiving"

@main
struct LansliceControls: WidgetBundle {
    var body: some Widget {
        ReceivingControl()
    }
}

struct ReceivingControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: controlKind, provider: ReceivingProvider()) { state in
            ControlWidgetToggle("Lanslice", isOn: state == .on, action: SetReceiving()) { isOn in
                Label(
                    state == .locked ? "Read-only" : isOn ? "Receiving" : "Off",
                    image: "QuickShare")
            }
            // Control Center draws an "on" tile as this colour on white.
            .tint(.black)
            .disabled(state == .locked)
        }
        .displayName("Lanslice")
        .description("Turn receiving files with Quick Share on or off.")
    }
}

enum ReceivingState: String, Sendable {
    case on, off, locked
}

struct ReceivingProvider: ControlValueProvider {
    let previewValue = ReceivingState.on

    func currentValue() async throws -> ReceivingState {
        Bridge.currentState()
    }
}

struct SetReceiving: SetValueIntent {
    static let title: LocalizedStringResource = "Receive with Lanslice"
    static let isDiscoverable = false

    @Parameter(title: "Receiving")
    var value: Bool

    func perform() async throws -> some IntentResult {
        try await Bridge.request(value)
        return .result()
    }
}

enum Bridge {
    /// Lanslice.app/Contents/PlugIns/LansliceControl.appex -> Lanslice.app
    private static let app = Bundle.main.bundleURL
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()

    private static var appID: String {
        Bundle(url: app)?.bundleIdentifier ?? "dev.lanslice.gui"
    }

    /// The real home folder; the sandbox points the usual APIs at a container.
    private static var folder: URL {
        let home = getpwuid(getuid()).map { String(cString: $0.pointee.pw_dir) } ?? NSHomeDirectory()
        return URL(fileURLWithPath: home)
            .appendingPathComponent("Library/Application Support/lanslice/control")
    }

    private static var isRunning: Bool {
        !NSRunningApplication.runningApplications(withBundleIdentifier: appID).isEmpty
    }

    static func currentState() -> ReceivingState {
        guard isRunning,
            let text = try? String(contentsOf: folder.appendingPathComponent("state"), encoding: .utf8)
        else { return .off }
        return ReceivingState(rawValue: text.trimmingCharacters(in: .whitespacesAndNewlines)) ?? .off
    }

    static func request(_ on: Bool) async throws {
        let running = isRunning
        // Not running already means not receiving.
        if !running && !on { return }
        try Data((on ? "on" : "off").utf8)
            .write(to: folder.appendingPathComponent("request"))
        if running {
            DistributedNotificationCenter.default().postNotificationName(
                Notification.Name(appID + ".control-request"), object: nil,
                userInfo: nil, deliverImmediately: true)
        } else {
            let options = NSWorkspace.OpenConfiguration()
            options.activates = false
            options.addsToRecentItems = false
            _ = try await NSWorkspace.shared.openApplication(at: app, configuration: options)
        }
        // The system reads the state again as soon as this returns.
        for _ in 0..<30 where currentState() != (on ? .on : .off) {
            try await Task.sleep(for: .milliseconds(100))
        }
    }
}
