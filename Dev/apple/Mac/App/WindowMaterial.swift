import AppKit
import SwiftUI

/// The desktop is sampled once. Controls use SwiftUI glass above this surface.
struct WindowMaterial: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        if reduceTransparency || contrast == .increased {
            Color(nsColor: .windowBackgroundColor)
        } else {
            DesktopBlur(dark: scheme == .dark)
                .overlay(scheme == .dark ? Color.black.opacity(0.56) : Color.white.opacity(0.68))
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

private struct DesktopBlur: NSViewRepresentable {
    let dark: Bool

    func makeNSView(context: Context) -> NSVisualEffectView {
        let effect = NSVisualEffectView()
        effect.blendingMode = .behindWindow
        effect.state = .active
        return effect
    }

    func updateNSView(_ effect: NSVisualEffectView, context: Context) {
        effect.material = dark ? .hudWindow : .underWindowBackground
    }
}

extension View {
    /// A one-pixel boundary separates controls from messages without a second blur layer.
    func windowBand(edge: VerticalEdge) -> some View {
        background(Color.primary.opacity(0.04))
            .overlay(alignment: edge == .top ? .top : .bottom) { Divider() }
    }
}
