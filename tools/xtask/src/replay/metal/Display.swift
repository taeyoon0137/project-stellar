// Linked only into the measurement build. All events stay in this process.
import AppKit
import QuartzCore

private final class Timings: @unchecked Sendable {
    static let shared = Timings()
    private let input = DispatchSemaphore(value: 0)
    private let display = DispatchSemaphore(value: 0)
    // Each producer signals exactly once. The render thread consumes its
    // timestamp before requesting the next event or drawable.
    private var received = 0.0
    private var presented = 0.0

    func accept() {
        received = CACurrentMediaTime()
        input.signal()
    }

    func complete(_ drawable: MTLDrawable) {
        presented = drawable.presentedTime
        display.signal()
    }

    func dispatch(_ index: UInt) -> Double {
        DispatchQueue.main.async {
            guard let event = NSEvent.otherEvent(
                with: .applicationDefined, location: .zero, modifierFlags: [],
                timestamp: CACurrentMediaTime(), windowNumber: 0, context: nil,
                subtype: 1234, data1: Int(index), data2: 0
            ) else { return }
            NSApp.postEvent(event, atStart: false)
        }
        return input.wait(timeout: .now() + 2) == .success ? received : 0
    }

    func wait() -> Double {
        guard display.wait(timeout: .now() + 2) == .success else {
            return -1
        }
        return presented
    }
}

// AppKit attaches the layer before the render thread starts. Only the
// render thread acquires drawables until the last submission finishes.
private final class DisplayLayer: CAMetalLayer, @unchecked Sendable {
    override func nextDrawable() -> CAMetalDrawable? {
        let drawable = super.nextDrawable()
        drawable?.addPresentedHandler { Timings.shared.complete($0) }
        return drawable
    }
}

@main
@MainActor
enum DisplayReplay {
    static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 160, height: 90),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false
        )
        panel.hidesOnDeactivate = false
        panel.ignoresMouseEvents = true
        panel.isFloatingPanel = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.hasShadow = false
        let layer = DisplayLayer()
        panel.contentView?.layer = layer
        panel.contentView?.wantsLayer = true
        if let screen = panel.screen ?? NSScreen.main {
            panel.setFrameOrigin(screen.visibleFrame.origin)
        }
        let monitor = NSEvent.addLocalMonitorForEvents(matching: .applicationDefined) { event in
            guard event.subtype.rawValue == 1234 else { return event }
            Timings.shared.accept()
            return nil
        }
        guard let monitor else { exit(1) }
        defer { NSEvent.removeMonitor(monitor) }
        DispatchQueue.main.async {
            panel.orderFrontRegardless()
            CATransaction.flush()
            DispatchQueue.global(qos: .userInteractive).async {
                let activity = ProcessInfo.processInfo.beginActivity(
                    options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical],
                    reason: "Measure interactive frame presentation"
                )
                let status = stellar_present_replay(
                    Unmanaged.passUnretained(layer).toOpaque(),
                    { Timings.shared.dispatch($0) }, { CACurrentMediaTime() },
                    { Timings.shared.wait() }
                )
                ProcessInfo.processInfo.endActivity(activity)
                DispatchQueue.main.async {
                    panel.orderOut(nil)
                    exit(status)
                }
            }
        }
        app.run()
    }
}
