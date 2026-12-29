import AppKit
for a in NSWorkspace.shared.runningApplications { print("app", a.localizedName ?? "-", a.bundleIdentifier ?? "-", a.processIdentifier) }
for w in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]] {
    print("window", w["kCGWindowOwnerName"] ?? "-", w["kCGWindowLayer"] ?? "-", w["kCGWindowBounds"] ?? "-")
}
print("voiceover", NSWorkspace.shared.isVoiceOverEnabled)
