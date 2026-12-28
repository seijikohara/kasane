// 入力ソースの確認と、アプリの画面の操作。script/test-input-source が使う。
//
// 使い方:
//   tool select <入力ソースの識別子>             入力ソースを選ぶ
//   tool current                                 選択中の入力ソースの識別子を表示する
//   tool list <識別子の先頭>                     有効な入力ソースの識別子を表示する
//   tool state <識別子の先頭>                    設置済みの入力ソースの状態を表示する
//   tool windows <アプリの名前>                  アプリのウィンドウの位置と大きさを表示する
//   tool ui <アプリの名前>                       アプリの画面の要素を表示する
//   tool click <アプリの名前> <文字列> [番号]    文字列を持つ要素をクリックする

import AppKit
import ApplicationServices
import Carbon

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("error: \(message)\n".utf8))
    exit(1)
}

func text(_ source: TISInputSource, _ key: CFString) -> String {
    guard let value = TISGetInputSourceProperty(source, key) else { return "" }
    return Unmanaged<CFString>.fromOpaque(value).takeUnretainedValue() as String
}

func flag(_ source: TISInputSource, _ key: CFString) -> Bool {
    guard let value = TISGetInputSourceProperty(source, key) else { return false }
    return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(value).takeUnretainedValue())
}

func sources(includingDisabled: Bool) -> [TISInputSource] {
    TISCreateInputSourceList(nil, includingDisabled).takeRetainedValue() as! [TISInputSource]
}

func application(_ name: String) -> AXUIElement {
    let applications = NSWorkspace.shared.runningApplications
    guard let found = applications.first(where: { $0.localizedName == name }) else {
        fail("\(name) が動いていない")
    }
    return AXUIElementCreateApplication(found.processIdentifier)
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}

func labels(_ element: AXUIElement) -> [String] {
    [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute, kAXIdentifierAttribute, kAXHelpAttribute]
        .compactMap { attribute(element, $0) as? String }
        .filter { !$0.isEmpty }
}

func frame(_ element: AXUIElement) -> CGRect {
    var origin = CGPoint.zero
    var size = CGSize.zero
    if let value = attribute(element, kAXPositionAttribute) { AXValueGetValue(value as! AXValue, .cgPoint, &origin) }
    if let value = attribute(element, kAXSizeAttribute) { AXValueGetValue(value as! AXValue, .cgSize, &size) }
    return CGRect(origin: origin, size: size)
}

/// メニューバーを除く要素を、親から子の順に渡す。
func walk(_ element: AXUIElement, depth: Int = 0, _ visit: (AXUIElement, Int) -> Void) {
    guard depth < 40 else { return }
    let role = attribute(element, kAXRoleAttribute) as? String ?? ""
    if role == kAXMenuBarRole { return }
    visit(element, depth)
    for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
        walk(child, depth: depth + 1, visit)
    }
}

func click(_ point: CGPoint) {
    for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
        CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?
            .post(tap: .cghidEventTap)
        usleep(80_000)
    }
}

let arguments = Array(CommandLine.arguments.dropFirst())
func argument(_ index: Int) -> String { arguments.count > index ? arguments[index] : "" }

switch argument(0) {
case "select":
    let found = sources(includingDisabled: false).first { text($0, kTISPropertyInputSourceID) == argument(1) }
    guard let source = found else { fail("有効な入力ソースに \(argument(1)) がない") }
    let status = TISSelectInputSource(source)
    if status != noErr { fail("入力ソースを選べない(エラー \(status))") }
case "current":
    print(text(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID))
case "list":
    sources(includingDisabled: false).map { text($0, kTISPropertyInputSourceID) }
        .filter { $0.hasPrefix(argument(1)) }.forEach { print($0) }
case "state":
    for source in sources(includingDisabled: true) {
        let identifier = text(source, kTISPropertyInputSourceID)
        guard identifier.hasPrefix(argument(1)) else { continue }
        print(
            identifier, text(source, kTISPropertyInputSourceType),
            "enabled=\(flag(source, kTISPropertyInputSourceIsEnabled))",
            "enableCapable=\(flag(source, kTISPropertyInputSourceIsEnableCapable))",
            "selectCapable=\(flag(source, kTISPropertyInputSourceIsSelectCapable))")
    }
case "windows":
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
    for window in windows {
        let owner = window[kCGWindowOwnerName as String] as? String ?? ""
        guard argument(1).isEmpty || owner == argument(1) else { continue }
        let bounds = CGRect(dictionaryRepresentation: window[kCGWindowBounds as String] as! CFDictionary)!
        print(owner, Int(bounds.minX), Int(bounds.minY), Int(bounds.width), Int(bounds.height))
    }
case "ui":
    walk(application(argument(1))) { element, depth in
        let role = attribute(element, kAXRoleAttribute) as? String ?? ""
        let bounds = frame(element)
        print(
            String(repeating: " ", count: depth) + role, labels(element),
            "\(Int(bounds.minX)),\(Int(bounds.minY)) \(Int(bounds.width))x\(Int(bounds.height))")
    }
case "click":
    let number = Int(argument(3)) ?? 0
    for _ in 0..<10 {
        var found: [CGRect] = []
        walk(application(argument(1))) { element, _ in
            if labels(element).contains(argument(2)), frame(element).width > 0 { found.append(frame(element)) }
        }
        if found.count > number {
            let bounds = found[number]
            print("click", argument(2), bounds)
            click(CGPoint(x: bounds.midX, y: bounds.midY))
            exit(0)
        }
        sleep(1)
    }
    fail("\(argument(1)) に \(argument(2)) がない")
default:
    fail("不明な操作である")
}
