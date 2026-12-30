// 入力ソースの確認と、アプリの画面の操作。script/test-input-source が使う。
//
// アプリは、画面に表示する名前で指定する。要素は、名前、説明、値のどれかで指定する。
//
//   added <識別子の先頭>            追加済みの入力ソースの識別子を表示する
//   choose <名前>                   メニューバーの入力メニューで、入力ソースを選ぶ
//   current                         選択中の入力ソースの識別子を表示する
//   shows <アプリ> <文字列>         要素があれば yes、なければ no を表示する
//   click <アプリ> <文字列> [番号] [回数]
//                                   要素の位置を、続けてクリックする。番号は 0 から数え、-1 は最後を
//                                   表す
//   hover <アプリ> <文字列>         ポインタを要素の中央に移す
//   drag <アプリ> <文字列> <右> <下>
//                                   アプリを手前に移さずに、要素をドラッグする
//   activate <アプリ>               アプリを手前に表示する
//   front                           手前のアプリの名前を表示する
//   text <アプリ>                   複数行の入力欄の内容を表示する。改行を「⏎」で表す
//   title <アプリ>                  ウィンドウの題名を表示する
//   panels <アプリ>                 アプリがメニューより手前に表示するウィンドウの数を表示する
//   windows <アプリ>                支援技術に公開するウィンドウの数を表示する
//   place <アプリ> <入力先>         ウィンドウが、入力先の最後の行のどの側にあるかを表示する
//   left <アプリ>                   panels のウィンドウの左端の位置を表示する
//   hue <アプリ>                    ウィンドウで最も広い、鮮やかな色の色相(0 から 359)を表示する。
//                                   panels のウィンドウを優先する。鮮やかな色がない場合は none になる
//   menu <アプリ> <メニュー>        メニューバーのメニューにある項目の名前を表示する
//   item <アプリ> <項目>            メニューバーのメニューの項目を選ぶ
//   press <アプリ> <文字列>         VoiceOver と同じ「押す」の操作を、要素に送る
//   scroll <アプリ> <行数>          ウィンドウの上で、マウスのホイールを回す。正は上を表す
//   fullscreen <アプリ>             ウィンドウをフルスクリーンにする
//   type <英小文字>                 キーを順に押す
//   key <キーコード>...             キーを順に押す。「control+shift+15」のように修飾を付けられる。
//                                   「jis+39」のように書くと、JIS キーボードのキーになる
//   memory <プロセス ID>            メモリの現在の値と最大の値(MB)を表示する
//   cpu <プロセス ID> <秒数>        測定した秒数の間の、CPU の使用率(%)を表示する
//   dump <アプリ>                   すべての要素を表示する。テストの失敗の調査に使う

import AppKit
import ApplicationServices
import Carbon

/// 要素が現れるまで待つ回数と間隔。
let attempts = 20
let interval: useconds_t = 500_000
/// 開いたメニューに、項目が現れるまで待つ回数。
let menuAttempts = 4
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

/// 要素が現れるまで待つ。番号は 0 から数え、-1 は最後を表す。
func waitForElement(_ name: String, _ text: String, _ number: Int = 0) -> AXUIElement {
    for _ in 0..<attempts {
        let found = matches(name, text)
        if let element = number < 0 ? found.last : found.dropFirst(number).first { return element }
        usleep(interval)
    }
    fail("\(name) に「\(text)」がない")
}

func activate(_ name: String) {
    guard let application = application(name) else { fail("\(name) が動いていない") }
    let element = AXUIElementCreateApplication(application.processIdentifier)
    AXUIElementSetAttributeValue(element, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    usleep(interval)
}

/// アプリがメニューより手前に表示しているウィンドウの範囲を返す。
func panels(of name: String) -> [CGRect] {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
    return windows.filter {
        $0[kCGWindowOwnerName as String] as? String == name
            && $0[kCGWindowLayer as String] as? Int ?? 0 > 0
    }.compactMap { CGRect(dictionaryRepresentation: $0[kCGWindowBounds as String] as! CFDictionary) }
}

/// 画面の範囲で最も広い、鮮やかな色の色相を、度の単位で返す。鮮やかな色がない場合は nil を返す。
func dominantHue(in area: CGRect) -> Int? {
    /// 背景と文字の色を除く、彩度と明度の下限。
    let minSaturation: CGFloat = 0.4
    let minBrightness: CGFloat = 0.3
    let file = FileManager.default.temporaryDirectory
        .appendingPathComponent("\(UUID().uuidString).png")
    defer { try? FileManager.default.removeItem(at: file) }
    let capture = Process()
    capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    let position = [area.minX, area.minY, area.width, area.height].map { "\(Int($0))" }
    capture.arguments = ["-x", "-R", position.joined(separator: ","), file.path]
    try? capture.run()
    capture.waitUntilExit()
    guard let data = try? Data(contentsOf: file), let image = NSBitmapImageRep(data: data) else {
        fail("画面を撮影できない")
    }
    var counts: [Int: Int] = [:]
    for y in 0..<image.pixelsHigh {
        for x in 0..<image.pixelsWide {
            guard let color = image.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
                color.saturationComponent >= minSaturation, color.brightnessComponent >= minBrightness
            else { continue }
            counts[Int(color.hueComponent * 360) % 360, default: 0] += 1
        }
    }
    return counts.max { $0.value < $1.value }?.key
}

/// 複数行の入力欄の、最後の行の先頭の文字の範囲を返す。
func lastLine(of name: String) -> CGRect? {
    guard let area = elements(of: name).first(where: { role($0.element) == kAXTextAreaRole })?.element,
        let text = attribute(area, kAXValueAttribute) as? String
    else { return nil }
    let start = (text as NSString).range(of: "\n", options: .backwards)
    var range = CFRange(location: start.location == NSNotFound ? 0 : start.location + 1, length: 1)
    var value: CFTypeRef?
    AXUIElementCopyParameterizedAttributeValue(
        area, kAXBoundsForRangeParameterizedAttribute as CFString,
        AXValueCreate(.cfRange, &range)!, &value)
    guard let value else { return nil }
    var bounds = CGRect.zero
    AXValueGetValue(value as! AXValue, .cgRect, &bounds)
    return bounds
}

func menuBar(of name: String) -> AXUIElement? {
    application(name)
        .flatMap { attribute(AXUIElementCreateApplication($0.processIdentifier), kAXMenuBarAttribute) }
        .map { $0 as! AXUIElement }
}

/// メニューバーのメニューの項目を、深さによらず探す。
func menuItem(_ title: String, in element: AXUIElement) -> AXUIElement? {
    for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
        if role(child) == kAXMenuItemRole, labels(child).contains(title) { return child }
        if let found = menuItem(title, in: child) { return found }
    }
    return nil
}

// MARK: - キーとマウス

/// US 配列の、a から z のキーコード。
let letters: [CGKeyCode] = [
    0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6,
]

let modifiers: [String: CGEventFlags] = [
    "command": .maskCommand, "control": .maskControl, "shift": .maskShift,
]

/// JIS キーボードを表す種類の番号。`KBGetLayoutType` が JIS と判定する。
let jisKeyboard: CGEventSourceKeyboardType = 42

/// キーを押して離す。
///
/// イベントの発生元は、直前に送ったキーの修飾を次のキーに引き継ぐ。矢印キーの Fn が残ると「e」が
/// 絵文字の画面を開く Fn+E になり、⌃⌫ の Control が残ると F10 が ⌃F10 になる。修飾を残さない
/// ため、システムの状態と分けた発生元をキーごとに作る。
func press(_ code: CGKeyCode, _ flags: CGEventFlags = [], isJIS: Bool = false) {
    let keyboard = CGEventSource(stateID: .privateState)
    if isJIS { keyboard?.keyboardType = jisKeyboard }
    for isDown in [true, false] {
        let event = CGEvent(keyboardEventSource: keyboard, virtualKey: code, keyDown: isDown)
        if !flags.isEmpty { event?.flags = flags }
        event?.post(tap: .cghidEventTap)
        usleep(keyInterval / 2)
    }
}

/// 「control+shift+15」のように書いたキーを押す。
func press(_ description: String) {
    let parts = description.split(separator: "+").map(String.init)
    guard let code = parts.last.flatMap(CGKeyCode.init) else {
        fail("キーコードではない: \(description)")
    }
    var flags: CGEventFlags = []
    let isJIS = parts.first == "jis"
    for name in parts.dropFirst(isJIS ? 1 : 0).dropLast() {
        guard let flag = modifiers[name] else { fail("不明な修飾である: \(name)") }
        flags.insert(flag)
    }
    press(code, flags, isJIS: isJIS)
}

func sendMouse(_ types: [CGEventType], at point: CGPoint) {
    for type in types {
        let event = CGEvent(
            mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)
        // 直前に送ったキーの修飾は、離した後も残る。⌘ が残ると、メニューバーの項目が開かない。
        event?.flags = []
        event?.post(tap: .cghidEventTap)
        usleep(keyInterval)
    }
}

func click(_ point: CGPoint) {
    sendMouse([.mouseMoved, .leftMouseDown, .leftMouseUp], at: point)
}

func center(_ element: AXUIElement) -> CGPoint {
    CGPoint(x: frame(element).midX, y: frame(element).midY)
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
    click(center(button))
    var items: [AXUIElement] = []
    // macOS は、メニューを開いた後に項目を加える。
    for _ in 0..<menuAttempts {
        usleep(interval)
        let menu = (attribute(button, kAXChildrenAttribute) as? [AXUIElement])?.first
        items = menu.flatMap { attribute($0, kAXChildrenAttribute) as? [AXUIElement] } ?? []
        if let item = items.first(where: { labels($0).contains(title) && frame($0).width > 0 }) {
            click(center(item))
            usleep(interval)
            return true
        }
    }
    print("入力メニュー: \(items.map(labels))")
    // Esc キーは、メニューが閉じている場合に、手前のアプリに届く。
    if let menu = (attribute(button, kAXChildrenAttribute) as? [AXUIElement])?.first {
        AXUIElementPerformAction(menu, kAXCancelAction as CFString)
    }
    return false
}

// MARK: - プロセスの測定

/// 文字列で指定したプロセスの、起動してからの資源の使用量を返す。
func usage(of process: String) -> rusage_info_v4 {
    var info = rusage_info_v4()
    let result = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
            proc_pid_rusage(pid_t(process) ?? -1, RUSAGE_INFO_V4, $0)
        }
    }
    guard result == 0 else { fail("プロセスを測定できない: \(process)") }
    return info
}

/// CPU を使った時間(秒)を返す。macOS は、`mach_absolute_time` の単位で記録する。
func cpuTime(of process: String) -> Double {
    var timebase = mach_timebase_info()
    mach_timebase_info(&timebase)
    let info = usage(of: process)
    let ticks = Double(info.ri_user_time + info.ri_system_time)
    return ticks * Double(timebase.numer) / Double(timebase.denom) / Double(NSEC_PER_SEC)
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
    let element = waitForElement(argument(1), argument(2), Int(argument(3)) ?? 0)
    // 入力メソッドを手前にすると、入力先のアプリの入力が終わる。
    if application(argument(1))?.activationPolicy == .regular { activate(argument(1)) }
    let point = center(element)
    for _ in 0..<(Int(argument(4)) ?? 1) { click(point) }
case "hover":
    sendMouse([.mouseMoved], at: center(waitForElement(argument(1), argument(2))))
case "drag":
    let element = waitForElement(argument(1), argument(2))
    guard let right = Double(argument(3)), let down = Double(argument(4)) else {
        fail("距離ではない: \(argument(3)) \(argument(4))")
    }
    let start = center(element)
    let end = CGPoint(x: start.x + right, y: start.y + down)
    sendMouse([.mouseMoved, .leftMouseDown], at: start)
    sendMouse([.leftMouseDragged, .leftMouseDragged, .leftMouseUp], at: end)
case "activate":
    activate(argument(1))
case "front":
    print(NSWorkspace.shared.frontmostApplication?.localizedName ?? "")
case "text":
    let area = elements(of: argument(1)).first { role($0.element) == kAXTextAreaRole }
    let text = area.flatMap { attribute($0.element, kAXValueAttribute) as? String } ?? ""
    print(text.replacingOccurrences(of: "\n", with: "⏎"))
case "title":
    let window = elements(of: argument(1)).first { role($0.element) == kAXWindowRole }
    print(window.flatMap { attribute($0.element, kAXTitleAttribute) as? String } ?? "")
case "panels":
    print(panels(of: argument(1)).count)
case "left":
    guard let panel = panels(of: argument(1)).first else { fail("ウィンドウがない") }
    print(Int(panel.minX))
case "hue":
    let window = elements(of: argument(1)).first { role($0.element) == kAXWindowRole }
    guard let area = panels(of: argument(1)).first ?? window.map({ frame($0.element) }) else {
        fail("ウィンドウがない")
    }
    print(dominantHue(in: area).map(String.init) ?? "none")
case "windows":
    print(elements(of: argument(1)).filter { role($0.element) == kAXWindowRole }.count)
case "place":
    guard let panel = panels(of: argument(1)).first else { fail("ウィンドウがない") }
    guard let line = lastLine(of: argument(2)) else { fail("行の位置を取得できない") }
    let screens = NSScreen.screens.map { screen in
        // 画面の座標は、主画面の左上を原点とする。
        CGRect(
            x: screen.frame.minX, y: NSScreen.screens[0].frame.maxY - screen.frame.maxY,
            width: screen.frame.width, height: screen.frame.height)
    }
    FileHandle.standardError.write(Data("ウィンドウ \(panel)、行 \(line)、画面 \(screens)\n".utf8))
    if !screens.contains(where: { $0.contains(panel) }) {
        print("outside")
    } else if panel.intersects(line) {
        print("over")
    } else if panel.minY >= line.maxY {
        print("below")
    } else if panel.maxY <= line.minY {
        print("above")
    } else {
        print(panel.maxX <= line.minX ? "left" : "right")
    }
case "menu":
    let menu = menuBar(of: argument(1)).flatMap { bar in
        (attribute(bar, kAXChildrenAttribute) as? [AXUIElement])?
            .first { labels($0).contains(argument(2)) }
    }
    guard let menu, let content = (attribute(menu, kAXChildrenAttribute) as? [AXUIElement])?.first else {
        fail("「\(argument(2))」のメニューがない")
    }
    let items = attribute(content, kAXChildrenAttribute) as? [AXUIElement] ?? []
    print(items.compactMap { labels($0).first }.joined(separator: "、"))
case "item":
    guard let bar = menuBar(of: argument(1)), let item = menuItem(argument(2), in: bar)
    else { fail("メニューに「\(argument(2))」がない") }
    guard AXUIElementPerformAction(item, kAXPressAction as CFString) == .success else {
        fail("「\(argument(2))」を選べない")
    }
case "press":
    guard let element = matches(argument(1), argument(2)).first else {
        fail("\(argument(1)) に「\(argument(2))」がない")
    }
    let result = AXUIElementPerformAction(element, kAXPressAction as CFString)
    guard result == .success else { fail("「\(argument(2))」を押せない: \(result.rawValue)") }
case "scroll":
    guard let panel = panels(of: argument(1)).first, let lines = Int32(argument(2)) else {
        fail("ウィンドウがない")
    }
    let point = CGPoint(x: panel.midX, y: panel.midY)
    CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left)?
        .post(tap: .cghidEventTap)
    usleep(keyInterval)
    let event = CGEvent(
        scrollWheelEvent2Source: nil, units: .line, wheelCount: 1, wheel1: lines, wheel2: 0, wheel3: 0)
    event?.location = point
    event?.post(tap: .cghidEventTap)
    usleep(interval)
case "fullscreen":
    guard let window = elements(of: argument(1)).first(where: { role($0.element) == kAXWindowRole }),
        AXUIElementSetAttributeValue(window.element, "AXFullScreen" as CFString, kCFBooleanTrue) == .success
    else { fail("フルスクリーンにできない") }
case "type":
    for scalar in argument(1).unicodeScalars {
        press(letters[Int(scalar.value - UnicodeScalar("a").value)])
    }
case "key":
    arguments.dropFirst().forEach { press($0) }
case "memory":
    let info = usage(of: argument(1))
    let megabytes = [info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint].map {
        String(format: "%.0f", Double($0) / 1_000_000)
    }
    print(megabytes.joined(separator: " "))
case "cpu":
    guard let seconds = UInt32(argument(2)), seconds > 0 else { fail("秒数ではない: \(argument(2))") }
    let start = cpuTime(of: argument(1))
    sleep(seconds)
    let used = cpuTime(of: argument(1)) - start
    print(String(format: "%.1f", used / Double(seconds) * 100))
case "dump":
    for (element, depth) in elements(of: argument(1)) {
        print(String(repeating: "  ", count: depth) + role(element), labels(element), frame(element))
    }
default:
    fail("不明な操作である: \(argument(0))")
}
