// 复用仓库的 1024 像素图标，在同色底上去掉透明通道，圆角由 iOS 绘制。
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let source = URL(fileURLWithPath: CommandLine.arguments[1])
let output = URL(fileURLWithPath: CommandLine.arguments[2])
guard let imageSource = CGImageSourceCreateWithURL(source as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(imageSource, 0, nil),
      image.width == 1024, image.height == 1024,
      let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
      let context = CGContext(data: nil, width: 1024, height: 1024, bitsPerComponent: 8,
                              bytesPerRow: 0, space: colorSpace,
                              bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue),
      let target = CGImageDestinationCreateWithURL(output as CFURL, UTType.png.identifier as CFString, 1, nil)
else { fatalError("无法初始化 iOS 图标") }
let bounds = CGRect(x: 0, y: 0, width: 1024, height: 1024)
context.setFillColor(red: 242 / 255, green: 236 / 255, blue: 226 / 255, alpha: 1)
context.fill(bounds)
context.draw(image, in: bounds)
guard let result = context.makeImage() else { fatalError("无法绘制 iOS 图标") }
CGImageDestinationAddImage(target, result, nil)
guard CGImageDestinationFinalize(target) else { fatalError("无法保存 iOS 图标") }
