// 手前でないアプリが送る通知を、VoiceOver が読み上げるかどうかを調べる(一時的)。
//
//   try-voiceover <記録のディレクトリ>
import AppKit
import Vision

let output = CommandLine.arguments[1]
let app = NSApplication.shared
app.setActivationPolicy(.accessory)

final class Rows: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    let names = ["apple row", "banana row", "guava row"]
    func numberOfRows(in tableView: NSTableView) -> Int { names.count }
    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        NSTextField(labelWithString: names[row])
    }
}

let panel = NSPanel(
    contentRect: NSRect(x: 700, y: 500, width: 200, height: 120),
    styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
panel.level = .popUpMenu
panel.hidesOnDeactivate = false
let rows = Rows()
let table = NSTableView(frame: NSRect(x: 0, y: 0, width: 200, height: 120))
table.addTableColumn(NSTableColumn(identifier: .init("name")))
table.dataSource = rows
table.delegate = rows
table.reloadData()
panel.contentView!.addSubview(table)

func announce(_ element: Any, _ text: String) {
    NSAccessibility.post(
        element: element, notification: .announcementRequested,
        userInfo: [
            .announcement: text, .priority: NSAccessibilityPriorityLevel.high.rawValue,
        ])
}

struct Trial {
    let name: String
    let word: String
    let action: () -> Void
}

let trials = [
    Trial(name: "手前でない NSApp", word: "apricot") { announce(NSApp!, "apricot") },
    Trial(name: "パネルを表示する", word: "guava") { panel.orderFrontRegardless() },
    Trial(name: "手前でないウィンドウ", word: "blueberry") { announce(panel, "blueberry") },
    Trial(name: "手前でないビュー", word: "cherry") { announce(panel.contentView!, "cherry") },
    Trial(name: "表の選択の変更", word: "banana") {
        table.selectRowIndexes([1], byExtendingSelection: false)
        NSAccessibility.post(element: table, notification: .selectedRowsChanged)
    },
    Trial(name: "焦点の変化の通知", word: "guava") {
        table.selectRowIndexes([2], byExtendingSelection: false)
        NSAccessibility.post(element: table, notification: .focusedUIElementChanged)
    },
    Trial(name: "パネルをキーウィンドウにして表示した後の NSApp", word: "damson") {
        panel.makeKeyAndOrderFront(nil)
        announce(NSApp!, "damson")
    },
    Trial(name: "手前に移した後の NSApp(比較の基準)", word: "elderberry") {
        app.activate(ignoringOtherApps: true)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { announce(NSApp!, "elderberry") }
    },
]

func capture(_ file: String) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    process.arguments = ["-x", file]
    try? process.run()
    process.waitUntilExit()
}

func recognize(_ file: String) -> [String] {
    let request = VNRecognizeTextRequest()
    request.recognitionLanguages = ["en-US"]
    try? VNImageRequestHandler(url: URL(fileURLWithPath: file)).perform([request])
    return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
}

DispatchQueue.global().async {
    sleep(2)
    for (index, trial) in trials.enumerated() {
        let front = NSWorkspace.shared.frontmostApplication?.localizedName ?? "?"
        DispatchQueue.main.async { trial.action() }
        var files: [String] = []
        for step in 0..<8 {
            usleep(300_000)
            let file = "\(output)/\(index)-\(trial.word)-\(step).png"
            capture(file)
            files.append(file)
        }
        let texts = Set(files.flatMap(recognize))
        let found = texts.filter { $0.localizedCaseInsensitiveContains(trial.word) }
        print("\(trial.name)(手前は \(front)): \(found.isEmpty ? "読まない" : "読む \(found)")")
        sleep(2)
    }
    exit(0)
}
app.run()
