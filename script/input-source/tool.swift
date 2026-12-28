// 入力ソースの選択と、画面にあるウィンドウの確認。script/test-input-source が使う。
//
// 使い方:
//   tool select <入力ソースの識別子>   入力ソースを選ぶ
//   tool current                       選択中の入力ソースの識別子を表示する
//   tool list <識別子の先頭>           有効な入力ソースの識別子を表示する
//   tool windows <アプリの名前>        アプリが表示しているウィンドウの大きさを表示する

import Carbon
import CoreGraphics
import Foundation

func identifier(of source: TISInputSource) -> String {
    guard let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return "" }
    return Unmanaged<CFString>.fromOpaque(value).takeUnretainedValue() as String
}

func enabledSources() -> [TISInputSource] {
    TISCreateInputSourceList(nil, false).takeRetainedValue() as! [TISInputSource]
}

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("error: \(message)\n".utf8))
    exit(1)
}

let arguments = CommandLine.arguments.dropFirst()
let value = arguments.dropFirst().first ?? ""
switch arguments.first {
case "select":
    guard let source = enabledSources().first(where: { identifier(of: $0) == value }) else {
        fail("有効な入力ソースに \(value) がない")
    }
    let status = TISSelectInputSource(source)
    if status != noErr { fail("入力ソースを選べない(エラー \(status))") }
case "current":
    print(identifier(of: TISCopyCurrentKeyboardInputSource().takeRetainedValue()))
case "list":
    enabledSources().map(identifier).filter { $0.hasPrefix(value) }.forEach { print($0) }
case "windows":
    let options: CGWindowListOption = [.optionOnScreenOnly]
    let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as! [[String: Any]]
    for window in windows where window[kCGWindowOwnerName as String] as? String == value {
        let bounds = CGRect(dictionaryRepresentation: window[kCGWindowBounds as String] as! CFDictionary)!
        print("\(Int(bounds.minX)) \(Int(bounds.minY)) \(Int(bounds.width)) \(Int(bounds.height))")
    }
default:
    fail("不明な操作である")
}
