import SwiftUI

/// Keep small labels legible over the window material, regardless of the wallpaper.
public enum EchoInk {
    public static var detail: Color {
        #if os(macOS)
        Color(nsColor: NSColor(name: nil) { appearance in
            switch appearance.bestMatch(from: [.aqua, .darkAqua, .accessibilityHighContrastAqua,
                                                .accessibilityHighContrastDarkAqua]) {
            case .accessibilityHighContrastDarkAqua: .white
            case .accessibilityHighContrastAqua: .black
            case .darkAqua: NSColor(srgbRed: 0.81, green: 0.81, blue: 0.85, alpha: 1)
            default: NSColor(srgbRed: 0.23, green: 0.23, blue: 0.27, alpha: 1)
            }
        })
        #else
        Color.secondary
        #endif
    }

    public static var raised: Color { Color.primary.opacity(0.075) }
}

/// Shared geometry for selfEcho's Liquid Glass control layer and content cards on macOS and iOS.
public enum SelfEchoMetrics {
    public static let bubbleRadius: CGFloat = 16
    public static let cardRadius: CGFloat = 16
    public static let composerRadius: CGFloat = 22
    public static let bannerRadius: CGFloat = 16
    public static let tileRadius: CGFloat = 12
}

/// A user-facing problem or error notice with a dismiss control.
///
/// Use `.floating` when anchored above scrolling content so it renders on the Liquid Glass layer;
/// use `.inline` inside forms and scrolling lists so glass never stacks inside the content layer.
public struct GlassNoticeBanner: View {
    public enum Placement: Sendable {
        case floating
        case inline
    }

    let text: String
    let placement: Placement
    let dismiss: () -> Void

    public init(text: String, placement: Placement = .floating, dismiss: @escaping () -> Void) {
        self.text = text
        self.placement = placement
        self.dismiss = dismiss
    }

    public var body: some View {
        let row = HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .accessibilityHidden(true)
            Text(text)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: dismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
                    .frame(width: 22, height: 22)
                    .contentShape(.circle)
            }
            .buttonStyle(.borderless)
            .accessibilityLabel("Dismiss")
        }
        .font(.callout)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)

        let shape = RoundedRectangle(cornerRadius: SelfEchoMetrics.bannerRadius, style: .continuous)
        switch placement {
        case .floating:
            row
                .glassEffect(.regular.tint(.orange.opacity(0.18)), in: shape)
        case .inline:
            row
                .background(.orange.opacity(0.12), in: shape)
                .overlay(shape.strokeBorder(.orange.opacity(0.24), lineWidth: 0.5))
        }
    }
}

/// Floating Liquid Glass pill that scrolls the chat back to the newest message.
public struct GlassJumpToLatestButton: View {
    let unseen: Int
    let action: () -> Void

    public init(unseen: Int, action: @escaping () -> Void) {
        self.unseen = unseen
        self.action = action
    }

    public var body: some View {
        let label = Label(unseen > 0 ? "\(unseen) new" : "Latest", systemImage: "arrow.down")
            .font(.callout.weight(.medium))

        if unseen > 0 {
            Button(action: action) { label }
                .buttonStyle(.glassProminent)
                .buttonBorderShape(.capsule)
                .glassEffectTransition(.materialize)
                .accessibilityLabel("Jump to \(unseen) new messages")
        } else {
            Button(action: action) { label }
                .buttonStyle(.glass)
                .buttonBorderShape(.capsule)
                .glassEffectTransition(.materialize)
                .accessibilityLabel("Go to the newest message")
        }
    }
}

/// Floating circular Liquid Glass pin badge overlaid on kept images.
public struct GlassPinBadge: View {
    public init() {}

    public var body: some View {
        Image(systemName: "pin.fill")
            .font(.caption.weight(.semibold))
            .foregroundStyle(.primary)
            .padding(6)
            .glassEffect(.regular, in: .circle)
            .accessibilityLabel("Kept")
    }
}

/// Floating Liquid Glass drop-target HUD shown while dragging files into the window.
public struct GlassDropOverlay: View {
    let title: String
    let systemImage: String

    public init(title: String, systemImage: String = "arrow.up.circle") {
        self.title = title
        self.systemImage = systemImage
    }

    public var body: some View {
        RoundedRectangle(cornerRadius: 18, style: .continuous)
            .strokeBorder(Color.accentColor.opacity(0.75), style: StrokeStyle(lineWidth: 2.5, dash: [8, 6]))
            .background(
                Color.accentColor.opacity(0.06),
                in: RoundedRectangle(cornerRadius: 18, style: .continuous)
            )
            .padding(12)
            .overlay {
                Label(title, systemImage: systemImage)
                    .font(.title3.weight(.medium))
                    .padding(.horizontal, 20)
                    .padding(.vertical, 12)
                    .glassEffect(.regular.tint(.accentColor.opacity(0.14)), in: .capsule)
            }
            .allowsHitTesting(false)
    }
}
