import SwiftUI

enum StellarColors {
}

struct StellarAccessibility00000000000d7000800000000000000d: ViewModifier {
    func body(content: Content) -> some View {
        content
            .accessibilityHidden(true)
    }
}

struct StellarAccessibility00000000000f7000800000000000000f: ViewModifier {
    func body(content: Content) -> some View {
        content
            .accessibilityHidden(true)
    }
}

struct StellarView: View {
    let onAction: (String) -> Void

    init(onAction: @escaping (String) -> Void = { _ in }) {
        self.onAction = onAction
    }

    var body: some View {
        node00000000000a7000800000000000000a
    }

    private var node00000000000a7000800000000000000a: some View {
        HStack(alignment: .top, spacing: 8) {
            node00000000000b7000800000000000000b
            node00000000000c7000800000000000000c
            node00000000000d7000800000000000000d
        }
        .frame(width: 500, height: 300, alignment: .topLeading)
        .padding(EdgeInsets(top: 0, leading: 10, bottom: 0, trailing: 0))
        .overlay(alignment: .topLeading) {
            node00000000000e7000800000000000000e
        }
    }

    private var node00000000000b7000800000000000000b: some View {
        Color.clear
        .frame(width: 0, height: 0)
        .frame(width: 100, height: 50, alignment: .topLeading)
    }

    private var node00000000000c7000800000000000000c: some View {
        Color.clear
        .frame(width: 0, height: 0)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .frame(height: 40, alignment: .topLeading)
        .overlay(alignment: .topLeading) {
            node00000000001070008000000000000010
        }
        .offset(x: 3, y: 4)
    }

    private var node00000000001070008000000000000010: some View {
        Color.clear
        .frame(width: 0, height: 0)
        .frame(width: 30, height: 10, alignment: .topLeading)
    }

    private var node00000000000d7000800000000000000d: some View {
        Color.clear
        .frame(width: 0, height: 0)
        .frame(width: 20, height: 20, alignment: .topLeading)
        .modifier(StellarAccessibility00000000000d7000800000000000000d())
    }

    private var node00000000000e7000800000000000000e: some View {
        Color.clear
        .frame(width: 0, height: 0)
        .frame(width: 30, height: 30, alignment: .topLeading)
        .offset(x: 7, y: 5)
    }
}
