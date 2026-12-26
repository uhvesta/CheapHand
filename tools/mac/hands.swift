// Works a window of another program on a Mac with a real mouse and real keys, by the lines of a
// script on its standard input. Places are counted from the top left of the window.
//
//   hands NAME < SCRIPT
//
//   click X Y [TIMES] [MODIFIERS]    drag X Y X Y [MODIFIERS]    key cmd+shift+left
//   type TEXT    wait SECONDS    shot FILE    clear    copied LABEL    size W H    front
import AppKit
import CoreGraphics

let name = CommandLine.arguments[1]
let source = CGEventSource(stateID: .hidSystemState)

func window() -> (pid_t, CGRect, CGWindowID)? {
    let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as! [[String: Any]]
    for w in all where ((w[kCGWindowOwnerName as String] as? String) ?? "").hasPrefix(name) && (w[kCGWindowLayer as String] as? Int) == 0 {
        let b = CGRect(dictionaryRepresentation: w[kCGWindowBounds as String] as! CFDictionary)!
        if b.height > 200 { return (w[kCGWindowOwnerPID as String] as! pid_t, b, w[kCGWindowNumber as String] as! CGWindowID) }
    }
    return nil
}
func nap(_ s: Double) { usleep(UInt32(s * 1_000_000)) }
func at(_ x: String, _ y: String) -> CGPoint {
    guard let w = window() else { print("no window"); exit(1) }
    let (x, y) = (Double(x)!, Double(y)!)
    return CGPoint(x: x < 0 ? w.1.maxX + x : w.1.minX + x, y: y < 0 ? w.1.maxY + y : w.1.minY + y)
}
func flags(_ names: [String]) -> CGEventFlags {
    var f: CGEventFlags = []
    for n in names {
        switch n {
        case "cmd": f.insert(.maskCommand)
        case "shift": f.insert(.maskShift)
        case "alt": f.insert(.maskAlternate)
        case "ctrl": f.insert(.maskControl)
        default: break
        }
    }
    return f
}
func mouse(_ t: CGEventType, _ p: CGPoint, _ n: Int64 = 1, _ f: CGEventFlags = []) {
    let e = CGEvent(mouseEventSource: source, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!
    e.setIntegerValueField(.mouseEventClickState, value: n)
    e.flags = f
    e.post(tap: .cghidEventTap)
    nap(0.03)
}
let codes: [String: CGKeyCode] = [
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17,
    "1": 18, "2": 19, "3": 20, "o": 31, "u": 32, "i": 34, "p": 35, "l": 37, "j": 38, "k": 40, "n": 45, "m": 46, " ": 49,
    "enter": 36, "tab": 48, "space": 49, "delete": 51, "escape": 53, "left": 123, "right": 124, "down": 125, "up": 126, "home": 115, "end": 119,
]
func key(_ what: String) {
    let parts = what.split(separator: "+").map(String.init)
    let f = flags(Array(parts.dropLast()))
    let code = codes[parts.last!]!
    let arrows: CGEventFlags = (123...126).contains(Int(code)) ? [.maskNumericPad, .maskSecondaryFn] : []
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)!
        e.flags = f.union(arrows)
        e.post(tap: .cghidEventTap)
        nap(0.03)
    }
}
setbuf(stdout, nil)
while let line = readLine() {
    let l = line.trimmingCharacters(in: .whitespaces)
    if l.isEmpty || l.hasPrefix("#") { continue }
    let p = l.split(separator: " ").map(String.init)
    switch p[0] {
    case "front":
        if let w = window() { NSRunningApplication(processIdentifier: w.0)?.activate(options: [.activateIgnoringOtherApps]); print("window \(w.1)") } else { print("no window"); exit(1) }
    case "click":
        let q = at(p[1], p[2])
        let n = p.count > 3 ? Int64(p[3])! : 1
        let f = p.count > 4 ? flags([p[4]]) : []
        mouse(.mouseMoved, q)
        for i in 1...n { mouse(.leftMouseDown, q, i, f); mouse(.leftMouseUp, q, i, f) }
    case "drag":
        let (a, b) = (at(p[1], p[2]), at(p[3], p[4]))
        let f = p.count > 5 ? flags([p[5]]) : []
        mouse(.mouseMoved, a)
        mouse(.leftMouseDown, a, 1, f)
        for i in 1...12 {
            let k = Double(i) / 12
            mouse(.leftMouseDragged, CGPoint(x: a.x + (b.x - a.x) * k, y: a.y + (b.y - a.y) * k), 1, f)
        }
        // It is held there for so many seconds.
        for _ in 0..<Int((p.count > 6 ? Double(p[6])! : 0.1) * 10) { nap(0.07); mouse(.leftMouseDragged, b, 1, f) }
        mouse(.leftMouseUp, b, 1, f)
    case "scroll":
        mouse(.mouseMoved, at(p[1], p[2]))
        for _ in 0..<abs(Int(p[3])!) {
            CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 1, wheel1: p[3].hasPrefix("-") ? -3 : 3, wheel2: 0, wheel3: 0)!.post(tap: .cghidEventTap)
            nap(0.03)
        }
    case "dark":
        let t = Process()
        t.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        t.arguments = ["-e", "tell application \"System Events\" to tell appearance preferences to set dark mode to \(p[1])"]
        try! t.run(); t.waitUntilExit(); nap(2)
    case "key": key(p[1])
    case "type":
        for c in l.dropFirst(5) {
            let u = Array(String(c).utf16)
            for down in [true, false] {
                let e = CGEvent(keyboardEventSource: source, virtualKey: codes[String(c)] ?? 0, keyDown: down)!
                if codes[String(c)] == nil { e.keyboardSetUnicodeString(stringLength: u.count, unicodeString: u) }
                e.flags = []
                e.post(tap: .cghidEventTap)
            }
            nap(0.02)
        }
    case "wait": nap(Double(p[1])!)
    case "shot":
        nap(0.4)
        let t = Process()
        t.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        t.arguments = ["-x", "-o", "-l", String(window()?.2 ?? 0), p[1]]
        try! t.run(); t.waitUntilExit()
    case "clear": NSPasteboard.general.clearContents()
    case "copied":
        nap(0.3)
        let s = NSPasteboard.general.string(forType: .string) ?? ""
        print("COPIED \(l.dropFirst(7)): \(s.debugDescription)")
        NSPasteboard.general.clearContents()
    default: print("what is \(l)?"); exit(1)
    }
    nap(0.12)
}
