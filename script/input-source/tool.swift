// 入力ソースの確認と、アプリの画面の操作。script/test-input-source が使う。
//
// アプリは、画面に表示する名前で指定する。要素は、名前、説明、値のどれかで指定する。
//
//   added <識別子の先頭>            追加済みの入力ソースの識別子を表示する
//   choose <名前>                   メニューバーの入力メニューで、入力ソースを選ぶ
//   current                         選択中の入力ソースの識別子を表示する
//   shows <アプリ> <文字列>         要素があれば yes、なければ no を表示する
//   click <アプリ> <文字列> [番号]  要素をクリックする。番号は 0 から数え、-1 は最後を表す
//   push <アプリ> <文字列>          スクロールの範囲の外にある要素も含めて、ボタンを押す
//   activate <アプリ>               アプリを手前に表示する
//   text <アプリ>                   複数行の入力欄の内容を表示する。改行を「⏎」で表す
//   title <アプリ>                  ウィンドウの題名を表示する
//   panels <アプリ>                 アプリがメニューより手前に表示するウィンドウの数を表示する
//   fill <アプリ> <番号> <英小文字> 1 行の入力欄の内容を置き換える。番号は 0 から数える
//   type <英小文字>                 キーを順に押す
//   key <キーコード>                キーを 1 回押す
//   dump <アプリ>                   すべての要素を表示する。テストの失敗の調査に使う

import AppKit
import ApplicationServices
import Carbon

/// 要素が現れるまで待つ回数と間隔。
let attempts = 20
let interval: useconds_t = 500_000
/// キーを押す間隔。速い入力に近い値とする。
let keyInterval: useconds_t = 60_000

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("error: \(message)\n".utf8))
    exit(1)
}

// MARK: - 入力ソース

func identifier(_ source: TISInputSource) -> String {
    guard let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return "" }
    return Unmanaged<CFString>.fromOpaque(value).takeUnretainedValue() as String
}

func addedSources() -> [TISInputSource] {
    TISCreateInputSourceList(nil, false).takeRetainedValue() as! [TISInputSource]
}

// MARK: - 画面の要素

func application(_ name: String) -> NSRunningApplication? {
    // 同じ名前のプロセスが複数ある場合は、Dock に現れるアプリを選ぶ。
    let found = NSWorkspace.shared.runningApplications.filter { $0.localizedName == name }
    return found.first { $0.activationPolicy == .regular } ?? found.first
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}

func role(_ element: AXUIElement) -> String {
    attribute(element, kAXRoleAttribute) as? String ?? ""
}

func labels(_ element: AXUIElement) -> [String] {
    [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute]
        .compactMap { attribute(element, $0) as? String }
        .filter { !$0.isEmpty }
}

func frame(_ element: AXUIElement) -> CGRect {
    var frame = CGRect.zero
    if let value = attribute(element, kAXPositionAttribute) {
        AXValueGetValue(value as! AXValue, .cgPoint, &frame.origin)
    }
    if let value = attribute(element, kAXSizeAttribute) {
        AXValueGetValue(value as! AXValue, .cgSize, &frame.size)
    }
    return frame
}

/// メニューバーを除くすべての要素を、親から子の順に返す。
func elements(of name: String) -> [(element: AXUIElement, depth: Int)] {
    guard let application = application(name) else { return [] }
    var found: [(AXUIElement, Int)] = []
    func visit(_ element: AXUIElement, _ depth: Int) {
        if role(element) == kAXMenuBarRole { return }
        found.append((element, depth))
        for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
            visit(child, depth + 1)
        }
    }
    visit(AXUIElementCreateApplication(application.processIdentifier), 0)
    return found
}

func matches(_ name: String, _ text: String) -> [AXUIElement] {
    elements(of: name).map(\.element).filter { labels($0).contains(text) && frame($0).width > 0 }
}

func activate(_ name: String) {
    guard let application = application(name) else { fail("\(name) が動いていない") }
    let element = AXUIElementCreateApplication(application.processIdentifier)
    AXUIElementSetAttributeValue(element, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    usleep(interval)
}

// MARK: - キーとマウス

/// US 配列の、a から z のキーコード。
let letters: [CGKeyCode] = [
    0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6,
]

/// 直前に押したキーの修飾を引き継がない、イベントの発生元。システムの状態を使うと、矢印キーの
/// Fn の修飾が次のキーに残り、「e」が絵文字の画面を開く Fn+E になる。
let keyboard = CGEventSource(stateID: .privateState)

func press(_ code: CGKeyCode, _ modifiers: CGEventFlags = []) {
    for isDown in [true, false] {
        let event = CGEvent(keyboardEventSource: keyboard, virtualKey: code, keyDown: isDown)
        event?.flags.formUnion(modifiers)
        event?.post(tap: .cghidEventTap)
        usleep(keyInterval / 2)
    }
}

func type(_ text: String) {
    for scalar in text.unicodeScalars {
        press(letters[Int(scalar.value - UnicodeScalar("a").value)])
    }
}

func click(_ point: CGPoint) {
    for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
        CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?
            .post(tap: .cghidEventTap)
        usleep(keyInterval)
    }
}

// MARK: - 入力メニュー

/// 入力メニューを開き、項目をクリックする。項目がない場合は、メニューを閉じて `false` を返す。
func chooseFromInputMenu(_ title: String) -> Bool {
    let agent = NSRunningApplication
        .runningApplications(withBundleIdentifier: "com.apple.TextInputMenuAgent").first
    guard let agent,
        let bar = attribute(
            AXUIElementCreateApplication(agent.processIdentifier), kAXExtrasMenuBarAttribute),
        let button = (attribute(bar as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement])?.first
    else { return false }
    func center(_ element: AXUIElement) -> CGPoint {
        CGPoint(x: frame(element).midX, y: frame(element).midY)
    }
    click(center(button))
    usleep(interval)
    let menu = (attribute(button, kAXChildrenAttribute) as? [AXUIElement])?.first
    let items = menu.flatMap { attribute($0, kAXChildrenAttribute) as? [AXUIElement] } ?? []
    guard let item = items.first(where: { labels($0).contains(title) && frame($0).width > 0 }) else {
        print("入力メニュー: \(items.map(labels))")
        press(CGKeyCode(kVK_Escape))
        return false
    }
    click(center(item))
    usleep(interval)
    return true
}

// MARK: - 操作

let arguments = Array(CommandLine.arguments.dropFirst())
func argument(_ index: Int) -> String { arguments.count > index ? arguments[index] : "" }

switch argument(0) {
case "added":
    addedSources().map(identifier).filter { $0.hasPrefix(argument(1)) }.forEach { print($0) }
case "choose":
    // TISSelectInputSource は使わない。外部のプログラムが日本語の入力ソースを選ぶと、アイコン
    // だけが変わり、入力先のアプリに届かないことがある。
    for _ in 0..<attempts {
        if chooseFromInputMenu(argument(1)) { exit(0) }
        usleep(interval)
    }
    fail("入力メニューに「\(argument(1))」がない")
case "current":
    print(identifier(TISCopyCurrentKeyboardInputSource().takeRetainedValue()))
case "shows":
    print(matches(argument(1), argument(2)).isEmpty ? "no" : "yes")
case "click":
    let number = Int(argument(3)) ?? 0
    for _ in 0..<attempts {
        let found = matches(argument(1), argument(2))
        if let element = number < 0 ? found.last : found.dropFirst(number).first {
            activate(argument(1))
            let frame = frame(element)
            click(CGPoint(x: frame.midX, y: frame.midY))
            exit(0)
        }
        usleep(interval)
    }
    fail("\(argument(1)) に「\(argument(2))」がない")
case "push":
    for _ in 0..<attempts {
        let button = elements(of: argument(1)).map(\.element)
            .first { role($0) == kAXButtonRole && labels($0).contains(argument(2)) }
        if let button {
            activate(argument(1))
            // ボタンが画面の下にある場合は、ボタンの真上の位置で、上に動くまでスクロールする。
            let bottom = NSScreen.main!.frame.height - 150
            for _ in 0..<200 where frame(button).midY > bottom {
                CGEvent(mouseEventSource: nil, mouseType: .mouseMoved,
                    mouseCursorPosition: CGPoint(x: frame(button).midX - 100, y: bottom - 150),
                    mouseButton: .left)?.post(tap: .cghidEventTap)
                CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: -60,
                    wheel2: 0, wheel3: 0)?.post(tap: .cghidEventTap)
                usleep(keyInterval)
            }
            usleep(interval * 2)
            let frame = frame(button)
            print("frame \(frame)")
            click(CGPoint(x: frame.midX, y: frame.midY))
            exit(0)
        }
        usleep(interval)
    }
    fail("\(argument(1)) に「\(argument(2))」のボタンがない")
case "activate":
    activate(argument(1))
case "text":
    let area = elements(of: argument(1)).first { role($0.element) == kAXTextAreaRole }
    let text = area.flatMap { attribute($0.element, kAXValueAttribute) as? String } ?? ""
    print(text.replacingOccurrences(of: "\n", with: "⏎"))
case "title":
    let window = elements(of: argument(1)).first { role($0.element) == kAXWindowRole }
    print(window.flatMap { attribute($0.element, kAXTitleAttribute) as? String } ?? "")
case "panels":
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
    let panels = windows.filter {
        $0[kCGWindowOwnerName as String] as? String == argument(1)
            && $0[kCGWindowLayer as String] as? Int ?? 0 > 0
    }
    print(panels.count)
case "fill":
    let fields = elements(of: argument(1)).map(\.element).filter { role($0) == kAXTextFieldRole }
    guard let field = fields.dropFirst(Int(argument(2)) ?? 0).first else {
        fail("\(argument(1)) に入力欄がない")
    }
    click(CGPoint(x: frame(field).midX, y: frame(field).midY))
    press(CGKeyCode(kVK_ANSI_A), .maskCommand)
    type(argument(3))
case "type":
    type(argument(1))
case "key":
    guard let code = CGKeyCode(argument(1)) else { fail("キーコードではない: \(argument(1))") }
    press(code)
case "dump":
    for (element, depth) in elements(of: argument(1)) {
        print(String(repeating: "  ", count: depth) + role(element), labels(element), frame(element))
    }
default:
    fail("不明な操作である: \(argument(0))")
}
