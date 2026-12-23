import AppKit

enum StellarColors {
}

@MainActor
enum StellarAccessibility {
    static func apply00000000000a7000800000000000000a(to view: NSView) {
        view.setAccessibilityElement(false)
    }

    static func apply00000000000b7000800000000000000b(to view: NSView) {
        view.setAccessibilityElement(false)
    }

    static func apply00000000000c7000800000000000000c(to view: NSView) {
        view.setAccessibilityElement(false)
    }

    static func apply00000000001070008000000000000010(to view: NSView) {
        view.setAccessibilityElement(false)
    }

    static func apply00000000000d7000800000000000000d(to view: NSView) {
        view.setAccessibilityElement(false)
        view.setAccessibilityChildren([])
    }

    static func apply00000000000e7000800000000000000e(to view: NSView) {
        view.setAccessibilityElement(false)
    }

    static func apply00000000000f7000800000000000000f(to view: NSView) {
        view.setAccessibilityElement(false)
        view.setAccessibilityChildren([])
    }
}

@MainActor
final class StellarActionTarget: NSObject {
    private let handler: () -> Void

    init(_ handler: @escaping () -> Void) {
        self.handler = handler
    }

    @objc func fire() {
        handler()
    }
}

@MainActor
final class StellarView: NSView {
    let onAction: (String) -> Void
    private var views: [String: NSView] = [:]
    private var targets: [StellarActionTarget] = []

    init(onAction: @escaping (String) -> Void = { _ in }) {
        self.onAction = onAction
        super.init(frame: .zero)
        let root = makeNode00000000000a7000800000000000000a()
        addSubview(root)
        root.leadingAnchor.constraint(equalTo: leadingAnchor).isActive = true
        root.topAnchor.constraint(equalTo: topAnchor).isActive = true
        root.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor).isActive = true
        applyAccessibility()
    }

    required init?(coder: NSCoder) {
        return nil
    }

    override var isFlipped: Bool { true }

    private func applyAccessibility() {
        if let view = views["00000000-000a-7000-8000-00000000000a"] {
            StellarAccessibility.apply00000000000a7000800000000000000a(to: view)
        }
        if let view = views["00000000-000b-7000-8000-00000000000b"] {
            StellarAccessibility.apply00000000000b7000800000000000000b(to: view)
        }
        if let view = views["00000000-000c-7000-8000-00000000000c"] {
            StellarAccessibility.apply00000000000c7000800000000000000c(to: view)
        }
        if let view = views["00000000-0010-7000-8000-000000000010"] {
            StellarAccessibility.apply00000000001070008000000000000010(to: view)
        }
        if let view = views["00000000-000d-7000-8000-00000000000d"] {
            StellarAccessibility.apply00000000000d7000800000000000000d(to: view)
        }
        if let view = views["00000000-000e-7000-8000-00000000000e"] {
            StellarAccessibility.apply00000000000e7000800000000000000e(to: view)
        }
    }

    private func makeNode00000000000a7000800000000000000a() -> NSView {
        let view = NSStackView()
        view.orientation = .horizontal
        view.alignment = .top
        view.spacing = 8
        view.edgeInsets = NSEdgeInsets(top: 0, left: 10, bottom: 0, right: 0)
        view.distribution = .fill
        let child1 = makeNode00000000000b7000800000000000000b()
        view.addArrangedSubview(child1)
        let child2 = makeNode00000000000c7000800000000000000c()
        view.addArrangedSubview(child2)
        child2.setContentHuggingPriority(.init(1), for: .horizontal)
        let child3 = makeNode00000000000d7000800000000000000d()
        view.addArrangedSubview(child3)
        view.translatesAutoresizingMaskIntoConstraints = false
        let overlay1 = makeNode00000000000e7000800000000000000e()
        view.addSubview(overlay1)
        overlay1.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 7).isActive = true
        overlay1.topAnchor.constraint(equalTo: view.topAnchor, constant: 5).isActive = true
        view.widthAnchor.constraint(equalToConstant: 510).isActive = true
        view.heightAnchor.constraint(equalToConstant: 300).isActive = true
        views["00000000-000a-7000-8000-00000000000a"] = view
        return view
    }

    private func makeNode00000000000b7000800000000000000b() -> NSView {
        let view = NSStackView()
        view.orientation = .vertical
        view.alignment = .leading
        view.spacing = 0
        view.translatesAutoresizingMaskIntoConstraints = false
        view.widthAnchor.constraint(equalToConstant: 100).isActive = true
        view.heightAnchor.constraint(equalToConstant: 50).isActive = true
        views["00000000-000b-7000-8000-00000000000b"] = view
        return view
    }

    private func makeNode00000000000c7000800000000000000c() -> NSView {
        let view = NSStackView()
        view.orientation = .vertical
        view.alignment = .leading
        view.spacing = 0
        view.translatesAutoresizingMaskIntoConstraints = false
        let overlay1 = makeNode00000000001070008000000000000010()
        view.addSubview(overlay1)
        overlay1.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 0).isActive = true
        overlay1.topAnchor.constraint(equalTo: view.topAnchor, constant: 0).isActive = true
        view.heightAnchor.constraint(equalToConstant: 40).isActive = true
        views["00000000-000c-7000-8000-00000000000c"] = view
        return view
    }

    private func makeNode00000000001070008000000000000010() -> NSView {
        let view = NSStackView()
        view.orientation = .vertical
        view.alignment = .leading
        view.spacing = 0
        view.translatesAutoresizingMaskIntoConstraints = false
        view.widthAnchor.constraint(equalToConstant: 30).isActive = true
        view.heightAnchor.constraint(equalToConstant: 10).isActive = true
        views["00000000-0010-7000-8000-000000000010"] = view
        return view
    }

    private func makeNode00000000000d7000800000000000000d() -> NSView {
        let view = NSView()
        view.translatesAutoresizingMaskIntoConstraints = false
        view.widthAnchor.constraint(equalToConstant: 20).isActive = true
        view.heightAnchor.constraint(equalToConstant: 20).isActive = true
        views["00000000-000d-7000-8000-00000000000d"] = view
        return view
    }

    private func makeNode00000000000e7000800000000000000e() -> NSView {
        let view = NSStackView()
        view.orientation = .vertical
        view.alignment = .leading
        view.spacing = 0
        view.translatesAutoresizingMaskIntoConstraints = false
        view.widthAnchor.constraint(equalToConstant: 30).isActive = true
        view.heightAnchor.constraint(equalToConstant: 30).isActive = true
        views["00000000-000e-7000-8000-00000000000e"] = view
        return view
    }
}
