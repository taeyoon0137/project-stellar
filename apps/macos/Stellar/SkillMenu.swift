import AppKit

/// The app menu item that installs, updates and removes the design guide for external agent tools (ADR-0227).
@MainActor
final class SkillMenu: NSObject {
    private static let shared = SkillMenu()
    private var busy = false

    static func add(to menu: NSMenu) {
        let title = String(localized: "Agent Design Guide…", comment: "App menu item")
        menu.addItem(withTitle: title, action: #selector(chooseLocation), keyEquivalent: "").target = shared
    }

    @objc private func chooseLocation() {
        guard !busy else { return }
        let choice = ask(
            String(localized: "Where should agents find the design guide?"),
            String(localized: "Choose the skills folder that your agent tool reads. The guide explains how to read and change a design. It does not connect an agent or give access to a project."),
            buttons: SkillInstaller.locations.map { "~/" + $0 } + [String(localized: "Cancel")]
        )
        guard SkillInstaller.locations.indices.contains(choice) else { return }
        let location = SkillInstaller.locations[choice]
        busy = true
        Task {
            defer { busy = false }
            do {
                let (installer, status) = try await Task.detached {
                    let installer = try SkillInstaller.bundled(location: location)
                    return (installer, try installer.status())
                }.value
                guard let action = review(status, at: installer.destination.path) else { return }
                try await Task.detached { try installer.apply(action, expected: status) }.value
                _ = ask(Self.done(action), installer.destination.path, buttons: [String(localized: "OK")])
            } catch {
                let problem = String(localized: "The design guide was not changed")
                _ = ask(problem, Self.explain(error), buttons: [String(localized: "OK")])
            }
        }
    }

    private func review(_ status: SkillInstaller.Status, at path: String) -> SkillInstaller.Action? {
        let cancel = String(localized: "Cancel")
        let remove = String(localized: "Move to Trash")
        switch status {
        case .missing:
            let title = String(localized: "Install the design guide?")
            return ask(title, path, buttons: [String(localized: "Install"), cancel]) == 0 ? .install : nil
        case .current:
            let title = String(localized: "The design guide is up to date")
            return ask(title, path, buttons: [String(localized: "OK"), remove]) == 1 ? .remove : nil
        case .outdated:
            let title = String(localized: "Update the design guide?")
            let text = String(localized: "The installed copy is from another version of Stellar. It goes to the Trash.")
            let choice = ask(title, text + "\n\n" + path, buttons: [String(localized: "Update"), cancel, remove])
            return choice == 0 ? .update : choice == 2 ? .remove : nil
        case .foreign:
            let title = String(localized: "Stellar will not change this folder")
            let text = String(localized: "It was edited or not installed by Stellar. To install the guide, move the folder away first.")
            _ = ask(title, text + "\n\n" + path, buttons: [String(localized: "OK")])
            return nil
        }
    }

    /// Shows a standard alert and returns the index of the chosen button.
    private func ask(_ title: String, _ text: String, buttons: [String]) -> Int {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = text
        for button in buttons { alert.addButton(withTitle: button) }
        return alert.runModal().rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
    }

    private static func done(_ action: SkillInstaller.Action) -> String {
        switch action {
        case .install: return String(localized: "The design guide is installed")
        case .update: return String(localized: "The design guide is updated")
        case .remove: return String(localized: "The design guide is in the Trash")
        }
    }

    private static func explain(_ error: Error) -> String {
        switch error as? SkillInstaller.Failure {
        case .noGuide: return String(localized: "This copy of Stellar does not contain the guide.")
        case .linked(let path):
            return String(localized: "This is a link or not a folder, so Stellar does not write there.") + "\n\n" + path
        case .changed: return String(localized: "The folder changed in the meantime. Try again.")
        case .kept(let path):
            return String(localized: "The earlier copy could not be put back. It is kept here.") + "\n\n" + path
        case nil: return error.localizedDescription
        }
    }
}
