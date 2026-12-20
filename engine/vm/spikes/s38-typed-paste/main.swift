// S38 entry point.  The definitions and application delegate are in
// s38.swift; they are linked with keyboard.swift and this main.swift.

import AppKit

let app = NSApplication.shared
let options = parseOptions()
let spike = Spike(options)
app.delegate = spike
app.setActivationPolicy(.accessory)
app.run()
