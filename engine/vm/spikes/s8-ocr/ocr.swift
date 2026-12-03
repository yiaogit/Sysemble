import Foundation
import CoreGraphics
import ImageIO
import Vision

struct Line: Codable {
    let text: String
    let confidence: Double
    let x: Double
    let y: Double
    let width: Double
    let height: Double
}

struct Result: Codable {
    let image: String
    let width: Int
    let height: Int
    let elapsed_ms: Int
    let lines: [Line]
}

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(("ocr: " + message + "\n").data(using: .utf8)!)
    exit(2)
}

func loadImage(_ path: String) -> CGImage {
    let url = URL(fileURLWithPath: path)
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
        fail("cannot decode PNG: \(path)")
    }
    return image
}

func transformed(_ image: CGImage, scale: Int, smooth: Bool, invert: Bool) -> CGImage {
    if scale == 1 && !invert { return image }
    let width = image.width * scale
    let height = image.height * scale
    let colorSpace = CGColorSpaceCreateDeviceRGB()
    let bytesPerRow = width * 4
    let data = UnsafeMutableRawPointer.allocate(byteCount: bytesPerRow * height, alignment: 1)
    defer { data.deallocate() }
    guard let context = CGContext(data: data, width: width, height: height,
                                  bitsPerComponent: 8, bytesPerRow: bytesPerRow,
                                  space: colorSpace,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
        fail("cannot create bitmap context")
    }
    context.interpolationQuality = smooth ? .high : .none
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    if invert {
        let pixels = data.bindMemory(to: UInt8.self, capacity: bytesPerRow * height)
        for i in stride(from: 0, to: bytesPerRow * height, by: 4) {
            pixels[i] = 255 - pixels[i]
            pixels[i + 1] = 255 - pixels[i + 1]
            pixels[i + 2] = 255 - pixels[i + 2]
        }
    }
    guard let result = context.makeImage() else { fail("cannot make image") }
    return result
}

func recognize(_ image: CGImage) -> [Line] {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = false
    let handler = VNImageRequestHandler(cgImage: image, options: [:])
    do { try handler.perform([request]) } catch { fail("recognition failed: \(error)") }
    guard let observations = request.results else { return [] }
    var lines: [Line] = []
    for observation in observations {
        guard let candidate = observation.topCandidates(1).first else { continue }
        let box = observation.boundingBox
        let x = box.minX * Double(image.width)
        let y = (1.0 - box.maxY) * Double(image.height)
        let w = box.width * Double(image.width)
        let h = box.height * Double(image.height)
        lines.append(Line(text: candidate.string,
                          confidence: Double(candidate.confidence),
                          x: x, y: y, width: w, height: h))
    }
    lines.sort {
        if abs($0.y - $1.y) > 2.0 { return $0.y < $1.y }
        return $0.x < $1.x
    }
    return lines
}

let args = CommandLine.arguments
var path: String?
var level = "accurate"
var scale = 1
var smooth = false
var invert = false
var language = false
var i = 1
while i < args.count {
    switch args[i] {
    case "--image":
        i += 1; guard i < args.count else { fail("--image needs a value") }; path = args[i]
    case "--level":
        i += 1; guard i < args.count, ["accurate", "fast"].contains(args[i]) else { fail("bad --level") }; level = args[i]
    case "--scale":
        i += 1; guard i < args.count, ["1", "2"].contains(args[i]) else { fail("bad --scale") }; scale = Int(args[i])!
    case "--smooth":
        smooth = true
    case "--invert":
        invert = true
    case "--language-correction":
        language = true
    case "--help", "-h":
        print("usage: ocr --image FILE [--level accurate|fast] [--scale 1|2] [--smooth] [--invert] [--language-correction]")
        exit(0)
    default:
        fail("unknown option: \(args[i])")
    }
    i += 1
}
guard let input = path else { fail("--image is required") }
let started = CFAbsoluteTimeGetCurrent()
let original = loadImage(input)
let image = transformed(original, scale: scale, smooth: smooth, invert: invert)
let request = VNRecognizeTextRequest()
request.recognitionLevel = level == "fast" ? .fast : .accurate
request.usesLanguageCorrection = language
let handler = VNImageRequestHandler(cgImage: image, options: [:])
do { try handler.perform([request]) } catch { fail("recognition failed: \(error)") }
struct Obs {
    let text: String
    let confidence: Double
    let x: Double
    let y: Double
    let width: Double
    let height: Double
    var centerY: Double { y + height / 2.0 }
}
var obs: [Obs] = []
for observation in request.results ?? [] {
    guard let candidate = observation.topCandidates(1).first else { continue }
    let box = observation.boundingBox
    obs.append(Obs(text: candidate.string,
                   confidence: Double(candidate.confidence),
                   x: box.minX * Double(image.width),
                   y: (1.0 - box.maxY) * Double(image.height),
                   width: box.width * Double(image.width),
                   height: box.height * Double(image.height)))
}
obs.sort { a, b in
    if abs(a.centerY - b.centerY) > 8.0 { return a.centerY < b.centerY }
    return a.x < b.x
}
var lines: [Line] = []
var group: [Obs] = []
func flushGroup() {
    guard !group.isEmpty else { return }
    group.sort { $0.x < $1.x }
    let text = group.map { $0.text }.joined(separator: " ")
    let minX = group.map { $0.x }.min() ?? 0
    let minY = group.map { $0.y }.min() ?? 0
    let maxX = group.map { $0.x + $0.width }.max() ?? minX
    let maxY = group.map { $0.y + $0.height }.max() ?? minY
    let conf = group.map { $0.confidence }.min() ?? 0
    lines.append(Line(text: text, confidence: conf, x: minX, y: minY,
                      width: maxX - minX, height: maxY - minY))
    group.removeAll()
}
for o in obs {
    if let first = group.first, abs(o.centerY - first.centerY) > 8.0 {
        flushGroup()
    }
    group.append(o)
}
flushGroup()
let elapsed = Int((CFAbsoluteTimeGetCurrent() - started) * 1000.0)
let result = Result(image: input, width: image.width, height: image.height,
                    elapsed_ms: elapsed, lines: lines)
let encoder = JSONEncoder()
encoder.outputFormatting = [.sortedKeys]
do {
    let data = try encoder.encode(result)
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write("\n".data(using: .utf8)!)
} catch { fail("cannot encode JSON: \(error)") }
