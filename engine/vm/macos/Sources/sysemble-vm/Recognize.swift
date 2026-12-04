// Text recognition for a single PNG file.
//
// The image is handed to the system recognizer unchanged; no scaling, color
// work, or other preprocessing. The recognized observations keep the
// recognizer's first-choice string and confidence. Their boxes arrive in
// normalized coordinates with the origin at the lower left, so this file
// converts them to pixel boxes with the origin at the upper left and keeps
// every box inside the image.

import CoreGraphics
import Foundation
import ImageIO
import Vision

struct RecognizeLine: Codable {
    let text: String
    let confidence: Double
    let x: Int
    let y: Int
    let width: Int
    let height: Int
}

struct RecognizeResult: Codable {
    let width: Int
    let height: Int
    let lines: [RecognizeLine]
}

private struct Observation {
    let text: String
    let confidence: Double
    let x: Double
    let y: Double
    let width: Double
    let height: Double

    var centerY: Double { y + height / 2 }
}

enum Recognize {
    static func run(path: String) throws -> Int32 {
        let image = try loadImage(path)
        let width = image.width
        let height = image.height
        guard width > 0, height > 0 else {
            throw HelperError.paths(oneLine("image has no pixels: \(path)"))
        }

        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = false
        request.recognitionLanguages = ["en-US"]
        if #available(macOS 13.0, *) {
            request.automaticallyDetectsLanguage = false
        }

        let handler = VNImageRequestHandler(cgImage: image, options: [:])
        do {
            try handler.perform([request])
        } catch {
            throw HelperError.paths(oneLine("text recognition failed: \(error.localizedDescription)"))
        }

        let observations = (request.results ?? []).compactMap { observation -> Observation? in
            guard let candidate = observation.topCandidates(1).first else { return nil }
            let text = candidate.string
            guard !text.isEmpty else { return nil }
            let box = observation.boundingBox
            let confidence = Double(candidate.confidence)
            return Observation(
                text: text,
                confidence: confidence.isFinite ? min(max(confidence, 0), 1) : 0,
                x: box.minX * Double(width),
                y: (1 - box.maxY) * Double(height),
                width: box.width * Double(width),
                height: box.height * Double(height)
            )
        }

        let grouped = groupRows(observations)
        var lines: [RecognizeLine] = []
        lines.reserveCapacity(grouped.count)
        for row in grouped {
            guard let first = row.first else { continue }
            let text = row.map(\.text).joined(separator: " ")
            let confidence = row.map(\.confidence).min() ?? first.confidence
            let minX = row.map(\.x).min() ?? first.x
            let minY = row.map(\.y).min() ?? first.y
            let maxX = row.map { $0.x + $0.width }.max() ?? (first.x + first.width)
            let maxY = row.map { $0.y + $0.height }.max() ?? (first.y + first.height)
            let box = clampedBox(
                x: minX,
                y: minY,
                width: maxX - minX,
                height: maxY - minY,
                imageWidth: width,
                imageHeight: height
            )
            let cleaned = text.replacingOccurrences(of: "\n", with: " ")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if cleaned.isEmpty { continue }
            lines.append(
                RecognizeLine(
                    text: cleaned,
                    confidence: confidence,
                    x: box.x,
                    y: box.y,
                    width: box.width,
                    height: box.height
                )
            )
        }

        let result = RecognizeResult(width: width, height: height, lines: lines)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        do {
            let data = try encoder.encode(result)
            var output = data
            output.append(Data("\n".utf8))
            FileHandle.standardOutput.write(output)
        } catch {
            throw HelperError.paths(oneLine("cannot encode the recognition result: \(error.localizedDescription)"))
        }
        return 0
    }

    private static func oneLine(_ text: String) -> String {
        text.unicodeScalars
            .map { CharacterSet.controlCharacters.contains($0) ? " " : String($0) }
            .joined()
    }

    private static func loadImage(_ path: String) throws -> CGImage {
        guard FileManager.default.fileExists(atPath: path) else {
            throw HelperError.paths(oneLine("cannot read image: \(path)"))
        }
        let url = URL(fileURLWithPath: path)
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              CGImageSourceGetCount(source) > 0,
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            throw HelperError.paths(oneLine("cannot decode image as PNG: \(path)"))
        }
        return image
    }

    /// Group observations that share a visual row (their centers are close
    /// vertically), sort each row left to right, and sort rows top to bottom.
    private static func groupRows(_ observations: [Observation]) -> [[Observation]] {
        let sorted = observations.sorted {
            if abs($0.centerY - $1.centerY) > 8 {
                return $0.centerY < $1.centerY
            }
            return $0.x < $1.x
        }
        var rows: [[Observation]] = []
        for observation in sorted {
            if let first = rows.last?.first,
               abs(observation.centerY - first.centerY) <= 8 {
                rows[rows.count - 1].append(observation)
            } else {
                rows.append([observation])
            }
        }
        return rows.map { row in
            row.sorted { $0.x < $1.x }
        }
    }

    private static func clampedBox(
        x: Double,
        y: Double,
        width: Double,
        height: Double,
        imageWidth: Int,
        imageHeight: Int
    ) -> (x: Int, y: Int, width: Int, height: Int) {
        let left = min(max(0, Int(x.rounded())), imageWidth - 1)
        let top = min(max(0, Int(y.rounded())), imageHeight - 1)
        var boxWidth = max(1, Int(width.rounded()))
        var boxHeight = max(1, Int(height.rounded()))
        if left + boxWidth > imageWidth {
            boxWidth = imageWidth - left
        }
        if top + boxHeight > imageHeight {
            boxHeight = imageHeight - top
        }
        return (left, top, max(1, boxWidth), max(1, boxHeight))
    }
}
