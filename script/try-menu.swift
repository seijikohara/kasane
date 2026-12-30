import AppKit
import Metal
// 引数: <項目の作り方> <設定の書き方>
final class D: NSObject, NSApplicationDelegate, NSMenuDelegate {
  let mode = CommandLine.arguments[1], defaults = CommandLine.arguments[2]
  let view = NSMenu(title: "表示")
  var window: NSWindow?
  @objc func own(_ s: Any?) {}
  func show(_ at: String) {
    print(mode, defaults, at, NSApp.isActive, view.items.map { "\($0.title)|\($0.isHidden ? "hidden" : "visible")|\($0.action.map(NSStringFromSelector) ?? "-")|\($0.keyEquivalent)|\($0.isAlternate)" })
  }
  func applicationDidFinishLaunching(_ n: Notification) {
    let main = NSMenu(); main.delegate = self
    let a = NSMenuItem(title: "A", action: nil, keyEquivalent: ""); a.submenu = NSMenu(title: "A"); main.addItem(a)
    let v = NSMenuItem(title: "表示", action: nil, keyEquivalent: ""); v.submenu = view; main.addItem(v)
    if mode != "none" { view.addItem(withTitle: "フルスクリーンにする", action: mode == "before" ? #selector(NSWindow.toggleFullScreen(_:)) : #selector(own(_:)), keyEquivalent: "f") }
    if mode != "nodelegate" { view.delegate = self }
    NSApp.mainMenu = main
    if mode == "after" || mode == "nodelegate" { view.items[0].action = #selector(NSWindow.toggleFullScreen(_:)) }
    show("set")
    let w = NSWindow(contentRect: NSRect(x: 100, y: 100, width: 300, height: 200), styleMask: [.titled, .resizable, .closable], backing: .buffered, defer: false)
    w.collectionBehavior = [.fullScreenPrimary]; w.makeKeyAndOrderFront(nil); window = w
    NSApp.activate(ignoringOtherApps: true)
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { self.show("0.5s") }
    DispatchQueue.main.asyncAfter(deadline: .now() + 5) { self.show("5s \(Bundle.main.preferredLocalizations)"); exit(0) }
  }
}
if CommandLine.arguments[1] == "gpu" {
  let d = MTLCreateSystemDefaultDevice()
  print("GPU", d?.name ?? "-", "apple7", d?.supportsFamily(.apple7) ?? false, "metal3", d?.supportsFamily(.metal3) ?? false, "unified", d?.hasUnifiedMemory ?? false)
  exit(0)
}
let key = "NSFullScreenMenuItemEverywhere"
switch CommandLine.arguments[2] {
case "register": UserDefaults.standard.register(defaults: [key: false])
case "set": UserDefaults.standard.set(false, forKey: key)
default: UserDefaults.standard.removeObject(forKey: key)
}
let d = D(); NSApplication.shared.delegate = d; NSApp.setActivationPolicy(.regular); NSApp.run()
