// Asks Control Center to read the tile's state again. A separate short-lived
// process, so the app itself never loads WidgetKit. It lives in Contents/MacOS
// because only there does it count as part of Lanslice.app.

import WidgetKit

@main
struct Reload {
    static func main() async {
        ControlCenter.shared.reloadControls(ofKind: "dev.lanslice.receiving")
        // The request is sent asynchronously; asking for a reply flushes it.
        _ = try? await ControlCenter.shared.currentControls()
    }
}
