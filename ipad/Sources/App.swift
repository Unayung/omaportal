import SwiftUI

@main
struct OmaportalApp: App {
    @State private var store = Store()
    @Environment(\.scenePhase) private var phase

    init() {
        // Rust only does this for programs of its own. Without it, writing to a connection
        // that has just closed ends the app.
        signal(SIGPIPE, SIG_IGN)
    }

    var body: some Scene {
        WindowGroup {
            Launcher()
                .environment(store)
                .preferredColorScheme(.dark)
                .tint(Style.accent)
        }
        .onChange(of: phase) { old, new in
            // iPadOS cuts the connections of an app that isn't there.
            if old == .background, new != .background { store.returned() }
        }
    }
}

enum Style {
    /// "iPad" or "iPhone".
    static let device = UIDevice.current.model
    static let accent = Color(red: 0.48, green: 0.64, blue: 0.97)
    static let background = Color(red: 0.11, green: 0.11, blue: 0.16)
    static let card = Color(red: 0.16, green: 0.17, blue: 0.23)
    static let warning = Color(red: 0.88, green: 0.69, blue: 0.41)
}
