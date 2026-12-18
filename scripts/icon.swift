import CoreGraphics
import Foundation
import ImageIO

#if !AS_LIBRARY
@main
#endif
enum AppIcon {
    static func main() {
        // Один знак «H» с линией показаний для всех размеров. Нет сторонних ресурсов.
        let output = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let space = CGColorSpace(name: CGColorSpace.sRGB)!
        for side in [16, 32, 128, 256, 512] {
            for scale in 1...2 {
                let pixels = side * scale
                let canvas = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8,
                                       bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
                canvas.scaleBy(x: CGFloat(pixels) / 1024, y: CGFloat(pixels) / 1024)
                let square = CGPath(roundedRect: CGRect(x: 96, y: 96, width: 832, height: 832),
                                    cornerWidth: 190, cornerHeight: 190, transform: nil)
                canvas.addPath(square)
                canvas.clip()
                let colors = [CGColor(red: 0.06, green: 0.12, blue: 0.23, alpha: 1),
                              CGColor(red: 0.12, green: 0.27, blue: 0.43, alpha: 1)] as CFArray
                let gradient = CGGradient(colorsSpace: space, colors: colors, locations: nil)!
                canvas.drawLinearGradient(gradient, start: CGPoint(x: 256, y: 90), end: CGPoint(x: 768, y: 936),
                                          options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
                canvas.setLineCap(.round)
                canvas.setLineJoin(.round)
                canvas.setLineWidth(86)
                canvas.setStrokeColor(CGColor(red: 0.84, green: 0.92, blue: 1, alpha: 1))
                for x in [CGFloat(301), CGFloat(723)] {
                    canvas.move(to: CGPoint(x: x, y: 304))
                    canvas.addLine(to: CGPoint(x: x, y: 720))
                    canvas.strokePath()
                }
                canvas.setStrokeColor(CGColor(red: 0.33, green: 0.93, blue: 0.74, alpha: 1))
                canvas.setLineWidth(57)
                canvas.addLines(between: [CGPoint(x: 301, y: 516), CGPoint(x: 407, y: 516), CGPoint(x: 476, y: 640),
                                          CGPoint(x: 555, y: 388), CGPoint(x: 617, y: 516), CGPoint(x: 723, y: 516)])
                canvas.strokePath()
                let name = "icon_\(side)x\(side)" + (scale == 2 ? "@2x" : "") + ".png"
                let url = output.appendingPathComponent(name)
                let destination = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil)!
                CGImageDestinationAddImage(destination, canvas.makeImage()!, nil)
                guard CGImageDestinationFinalize(destination) else { exit(1) }
            }
        }
    }
}
