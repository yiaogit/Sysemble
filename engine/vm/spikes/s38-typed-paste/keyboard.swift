// Shared by S38 part A and the S36 show path.  Key names and key codes are
// copied from crates/sysemble-runtime/src/target/keys.rs; the event routines
// are the S33/S38 changedraw path already verified in part A.

import AppKit
import CoreGraphics
import Foundation
import Virtualization

struct Key {
    let code: UInt16
    let shift: Bool
    let text: String
    let plain: String
}

struct Modifier {
    let code: UInt16
    let flag: NSEvent.ModifierFlags
    let rawDown: UInt
    let cg: CGEventFlags
}

let shiftKey = Modifier(code: 56, flag: .shift, rawDown: 0x20102, cg: .maskShift)
let controlKey = Modifier(code: 59, flag: .control, rawDown: 0x40101, cg: .maskControl)
let optionKey = Modifier(code: 58, flag: .option, rawDown: 0x80120, cg: .maskAlternate)
let commandKey = Modifier(code: 55, flag: .command, rawDown: 0x100108, cg: .maskCommand)

// Copied from crates/sysemble-runtime/src/target/keys.rs (read only): key code
// on a US keyboard.  The table is exported again in --mode table.
let plainCodes: [Character: UInt16] = [
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
    "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19,
    "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28,
    "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38,
    "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47,
    " ": 49, "`": 50, "\n": 36, "\t": 48, "\u{1b}": 53,
]
let shiftedOf: [Character: Character] = [
    "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8",
    "(": "9", ")": "0", "_": "-", "+": "=", "{": "[", "}": "]", "|": "\\", ":": ";",
    "\"": "'", "<": ",", ">": ".", "?": "/", "~": "`",
]

func keyFor(_ ch: Character) -> Key? {
    if ch == "\r" {
        return Key(code: 36, shift: false, text: "\n", plain: "\n")
    }
    if let code = plainCodes[ch] {
        return Key(code: code, shift: false, text: String(ch), plain: String(ch))
    }
    if let base = shiftedOf[ch], let code = plainCodes[base] {
        return Key(code: code, shift: true, text: String(ch), plain: String(base))
    }
    let lower = Character(String(ch).lowercased())
    if ch.isLetter, ch.isUppercase, let code = plainCodes[lower] {
        return Key(code: code, shift: true, text: String(ch), plain: String(lower))
    }
    return nil
}

let charTableText: String = {
    var s = ""
    for v in 32...126 { s.append(Character(UnicodeScalar(v)!)) }
    s += "\t\n"
    return s
}()

let mixed200Base64 = "ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj9AQUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVpbXF1eX2BhYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ent8fX4JClRoZSA1IFFVSUNLIGJyb3duIEZveGVzIEpVTVAgb3ZlciAxMyBsYXp5IGRvZ3MhIFRoZSA1IFFVSUNLIGJyb3duIEZveGVzIEpVTVAgb3ZlciAxMyBsYXp5IGRvZ3MhIFRoZSA1IFE="
let speed1024Base64 = "YUFiY0JkZUNmZ2hEaWpFa2xGbW5vR3BxSHJzSXR1dkp3eEt5ekwwMTJNMzRONTZPNzg5UCAsUS47UicvLVM9W1RdYFVcYWJWY2RXZWZYZ2hpWWprWmxtfm5vcCFxckBzdCN1dnckeHklejBeMTIzJjQ1KjY3KDg5ICksLl87JysvLT17W119YFx8YWJjOmRlImZnPGhpaj5rbD9tbkFvcHFCcnNDdHVEdnd4RXl6RjAxRzIzNEg1Nkk3OEo5ICxLLjtMJy9NLT1bTl1gT1xhUGJjZFFlZlJnaFNpamtUbG1Vbm9WcHFyV3N0WHV2WXd4eVp6MH4xMiEzNDVANjcjODkkICwuJTsnXi8tJj1bXSpgXChhYiljZGVfZmcraGl7amtsfW1ufG9wOnFycyJ0dTx2dz54eXo/MDFBMjNCNDU2Qzc4RDkgRSwuO0YnL0ctPUhbXWBJXGFKYmNLZGVmTGdoTWlqTmtsbU9ub1BwcVFyc3RSdXZTd3hUeXowVTEyVjM0VzU2N1g4OVkgLFouOyd+Ly0hPVtAXWBcI2FiJGNkJWVmZ15oaSZqaypsbW4ob3ApcXJfc3R1K3Z3e3h5fXowMXwyMzo0NSI2Nzg8OSA+LC4/OycvQS09QltdQ2BcYURiY0VkZUZmZ2hHaWpIa2xJbW5vSnBxS3JzTHR1dk13eE55ek8wMTJQMzRRNTZSNzg5UyAsVC47VScvLVY9W1ddYFhcYWJZY2RaZWZ+Z2hpIWprQGxtI25vcCRxciVzdF51dncmeHkqejAoMTIzKTQ1XzY3Kzg5IHssLn07J3wvLT06W10iYFw8YWJjPmRlP2ZnQWhpakJrbENtbkRvcHFFcnNGdHVHdnd4SHl6STAxSjIzNEs1Nkw3OE05ICxOLjtPJy9QLT1bUV1gUlxhU2JjZFRlZlVnaFZpamtXbG1Ybm9ZcHFyWnN0fnV2IXd4eUB6MCMxMiQzNDUlNjdeODkmICwuKjsnKC8tKT1bXV9gXCthYntjZGV9Zmd8aGk6amtsIm1uPG9wPnFycz90dUF2d0J4eXpDMDFEMjNFNDU2Rjc4RzkgSCwuO0knL0otPUtbXWBMXGFNYmNOZGVmT2doUGlqUWtsbVJub1NwcVRyc3RVdXZWd3hXeXowWDEyWTM0WjU2N344OSEgLEAuOycjLy0kPVslXWBcXmFiJmNkKmVmZyhoaSlqa19sbW4rb3B7cXJ9c3R1fHZ3Onh5InowMTwyMz40NT82NzhBOSBCLC5DOycvRC09RVtdRmBcYUdiY0hkZUlmZ2hKaWpLa2xMbW5vTXBxTnJzT3R1dlB3eFF5elIwMTJTMzRUNTZVNzg5ViAsVy47WCcvLVk9Ww=="

let mixed200: String = String(data: Data(base64Encoded: mixed200Base64)!, encoding: .utf8)!
let speed1024: String = String(data: Data(base64Encoded: speed1024Base64)!, encoding: .utf8)!

struct KeyStep {
    let delay: Double
    let kind: String
    let key: Key?
    let modifier: Modifier?
    let charIndex: Int
}

func stepsFor(_ text: String, hold: Double, gap: Double) -> [KeyStep] {
    var out: [KeyStep] = []
    var delay = 0.0
    for (index, ch) in text.enumerated() {
        guard let k = keyFor(ch) else { continue }
        if k.shift {
            out.append(KeyStep(delay: delay, kind: "shiftdown", key: nil,
                               modifier: shiftKey, charIndex: index))
            out.append(KeyStep(delay: hold, kind: "keydown", key: k,
                               modifier: nil, charIndex: index))
            out.append(KeyStep(delay: hold, kind: "keyup", key: k,
                               modifier: nil, charIndex: index))
            out.append(KeyStep(delay: gap, kind: "shiftup", key: nil,
                               modifier: shiftKey, charIndex: index))
            delay = gap
        } else {
            out.append(KeyStep(delay: delay, kind: "keydown", key: k,
                               modifier: nil, charIndex: index))
            out.append(KeyStep(delay: hold, kind: "keyup", key: k,
                               modifier: nil, charIndex: index))
            delay = gap
        }
    }
    return out
}

func normalizeNewlines(_ bytes: [UInt8]) -> [UInt8] {
    var out: [UInt8] = []
    var i = 0
    while i < bytes.count {
        if bytes[i] == 13 {
            out.append(10)
            if i + 1 < bytes.count && bytes[i + 1] == 10 { i += 1 }
        } else { out.append(bytes[i]) }
        i += 1
    }
    return out
}


// One synthetic key event for the view.  The timestamp and window number are
// read at call time, as in S38.
func makeViewKeyEvent(_ type: NSEvent.EventType, code: UInt16,
                      flags: NSEvent.ModifierFlags, text: String, plain: String,
                      windowNumber: Int) -> NSEvent? {
    return NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags,
                            timestamp: ProcessInfo.processInfo.systemUptime,
                            windowNumber: windowNumber, context: nil,
                            characters: text, charactersIgnoringModifiers: plain,
                            isARepeat: false, keyCode: code)
}

func deliverViewKeyEvent(_ event: NSEvent?, to view: VZVirtualMachineView) {
    guard let event else { return }
    switch event.type {
    case .keyDown: view.keyDown(with: event)
    case .keyUp: view.keyUp(with: event)
    case .flagsChanged: view.flagsChanged(with: event)
    default: break
    }
}

func sendModifierEvent(_ m: Modifier, down: Bool, to view: VZVirtualMachineView,
                       windowNumber: Int) {
    deliverViewKeyEvent(makeViewKeyEvent(.flagsChanged, code: m.code,
        flags: NSEvent.ModifierFlags(rawValue: down ? m.rawDown : 0x100),
        text: "", plain: "", windowNumber: windowNumber), to: view)
}

func sendKeyEventFor(_ k: Key, down: Bool, held: Modifier?,
                     to view: VZVirtualMachineView, windowNumber: Int) {
    var flags: NSEvent.ModifierFlags = held?.flag ?? []
    if let held { flags = NSEvent.ModifierFlags(rawValue: held.rawDown) }
    deliverViewKeyEvent(makeViewKeyEvent(down ? .keyDown : .keyUp, code: k.code,
        flags: flags, text: k.text, plain: k.plain, windowNumber: windowNumber), to: view)
}

func sendKeyStep(_ step: KeyStep, to view: VZVirtualMachineView, windowNumber: Int) {
    switch step.kind {
    case "shiftdown": sendModifierEvent(shiftKey, down: true, to: view, windowNumber: windowNumber)
    case "shiftup": sendModifierEvent(shiftKey, down: false, to: view, windowNumber: windowNumber)
    case "keydown": sendKeyEventFor(step.key!, down: true,
        held: step.key!.shift ? shiftKey : nil, to: view, windowNumber: windowNumber)
    case "keyup": sendKeyEventFor(step.key!, down: false,
        held: step.key!.shift ? shiftKey : nil, to: view, windowNumber: windowNumber)
    default: break
    }
}

func releaseAllKeyboardModifiers(to view: VZVirtualMachineView, windowNumber: Int) {
    for m in [shiftKey, controlKey, optionKey, commandKey] {
        sendModifierEvent(m, down: false, to: view, windowNumber: windowNumber)
    }
}
