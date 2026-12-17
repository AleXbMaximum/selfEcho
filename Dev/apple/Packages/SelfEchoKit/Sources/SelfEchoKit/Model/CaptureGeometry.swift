import CoreGraphics

/// Where a selection on a frozen display lies in that display's captured pixels.
public enum CaptureGeometry {
    /// `rect` is in points from the display's bottom-left corner, as an AppKit view measures it;
    /// the capture counts `scale` pixels to a point from its top-left corner. The result is
    /// clipped to the image, and `nil` when less than 2 pixels of it remain either way.
    public static func pixelRect(of rect: CGRect, scale: CGFloat, imageWidth: Int, imageHeight: Int) -> CGRect? {
        let height = CGFloat(imageHeight)
        let pixels = CGRect(
            x: (rect.minX * scale).rounded(.down),
            y: (height - rect.maxY * scale).rounded(.down),
            width: (rect.width * scale).rounded(),
            height: (rect.height * scale).rounded()
        ).intersection(CGRect(x: 0, y: 0, width: CGFloat(imageWidth), height: height))
        guard !pixels.isNull, pixels.width >= 2, pixels.height >= 2 else { return nil }
        return pixels
    }

    public static func crop(_ image: CGImage, to rect: CGRect, scale: CGFloat) -> CGImage? {
        guard let pixels = pixelRect(of: rect, scale: scale, imageWidth: image.width, imageHeight: image.height) else {
            return nil
        }
        return image.cropping(to: pixels)
    }
}
