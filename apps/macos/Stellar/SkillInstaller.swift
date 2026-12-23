import CryptoKit
import Darwin
import Foundation

/// Puts the bundled design guide into a skills folder that external agent tools read, and takes it out again (ADR-0227).
///
/// Stellar changes only a copy that it installed and that nobody has edited since. A copy carries the hash of its files in
/// an extended attribute, so any other folder with the same name stays as it is. Replaced and removed copies go to the
/// Trash. All calls read or write files, so make them off the main thread.
struct SkillInstaller: Sendable {
    enum Status: Sendable, Equatable {
        case missing, current, outdated
        /// Edited after the installation, or not installed by Stellar.
        case foreign
    }

    enum Action: Sendable { case install, update, remove }

    enum Failure: Error, Equatable {
        /// The app bundle has no guide.
        case noGuide
        /// A folder on the way is a link or not a folder, so the files would land somewhere else.
        case linked(String)
        /// The folder changed after the user looked at it. Nothing was changed.
        case changed
        /// The earlier copy could not be put back. It is kept at this path.
        case kept(String)
    }

    /// The skills folders below the home folder.
    static let locations = [".claude/skills", ".agents/skills"]
    static let name = "stellar-design"
    private static let files = ["SKILL.md", "SKILL.ko.md"]
    private static let attribute = "xyz.taeyoon.stellar.skill"

    let home: URL
    let location: String
    /// The bundled files in the order of `files`.
    let contents: [Data]
    /// Moves a folder to the Trash.
    var discard: @Sendable (URL) throws -> Void = { try FileManager.default.trashItem(at: $0, resultingItemURL: nil) }

    private var folder: URL { home.appendingPathComponent(location, isDirectory: true) }
    var destination: URL { folder.appendingPathComponent(Self.name, isDirectory: true) }

    static func bundled(location: String) throws -> SkillInstaller {
        let contents = files.compactMap { name in
            Bundle.main.url(forResource: name, withExtension: nil).flatMap { try? Data(contentsOf: $0) }
        }
        guard contents.count == files.count else { throw Failure.noGuide }
        let home = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
        return SkillInstaller(home: home, location: location, contents: contents)
    }

    func status() throws -> Status {
        try checkFolders()
        return Self.status(of: destination, bundled: Self.digest(contents))
    }

    /// Does what the user chose after seeing `expected`.
    func apply(_ action: Action, expected: Status) throws {
        guard try status() == expected else { throw Failure.changed }
        switch (action, expected) {
        case (.install, .missing), (.update, .outdated), (.remove, .current), (.remove, .outdated): break
        default: throw Failure.changed
        }
        let files = FileManager.default
        // Work in a folder next to the destination, so that one rename makes the whole change.
        let work = folder.appendingPathComponent(".stellar-\(UUID().uuidString)", isDirectory: true)
        try files.createDirectory(at: work, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let copy = work.appendingPathComponent(Self.name, isDirectory: true)
        do {
            if action != .remove { try write(to: copy) }
            // The folder may only just have been created.
            try checkFolders()
            switch action {
            case .install: try Self.rename(copy, destination, RENAME_EXCL)
            case .update: try Self.rename(copy, destination, RENAME_SWAP)
            case .remove: try Self.rename(destination, copy, RENAME_EXCL)
            }
            if action != .install {
                do {
                    // Look at what really moved. Somebody may have edited it until the last moment.
                    guard Self.status(of: copy, bundled: Self.digest(contents)) == expected else { throw Failure.changed }
                    try discard(copy)
                } catch {
                    let flag = action == .update ? RENAME_SWAP : RENAME_EXCL
                    guard (try? Self.rename(copy, destination, flag)) != nil else { throw Failure.kept(copy.path) }
                    throw error
                }
            }
        } catch {
            if case Failure.kept = error { throw error }
            try? files.removeItem(at: work)
            throw error
        }
        // Empty by now. A folder that is not stays.
        rmdir(work.path)
    }

    /// Refuses links between the home folder and the skills folder. Folders that do not exist yet are fine.
    private func checkFolders() throws {
        var path = home
        for part in location.split(separator: "/") {
            path.appendPathComponent(String(part), isDirectory: true)
            switch Self.kind(path) {
            case S_IFDIR: break
            case nil: return
            default: throw Failure.linked(path.path)
            }
        }
    }

    private func write(to copy: URL) throws {
        try FileManager.default.createDirectory(at: copy, withIntermediateDirectories: false)
        for (name, data) in zip(Self.files, contents) {
            try data.write(to: copy.appendingPathComponent(name), options: .withoutOverwriting)
        }
        let digest = Array(Self.digest(contents).utf8)
        guard setxattr(copy.path, Self.attribute, digest, digest.count, 0, XATTR_NOFOLLOW) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }

    private static func status(of copy: URL, bundled: String) -> Status {
        guard let kind = kind(copy) else { return .missing }
        var recorded = [UInt8](repeating: 0, count: 64)
        guard kind == S_IFDIR,
              getxattr(copy.path, attribute, &recorded, recorded.count, 0, XATTR_NOFOLLOW) == recorded.count,
              let names = try? FileManager.default.contentsOfDirectory(atPath: copy.path),
              Set(names).subtracting([".DS_Store"]) == Set(files) else { return .foreign }
        let contents = files.compactMap { name -> Data? in
            let file = copy.appendingPathComponent(name)
            return Self.kind(file) == S_IFREG ? try? Data(contentsOf: file) : nil
        }
        guard contents.count == files.count, Array(digest(contents).utf8) == recorded else { return .foreign }
        return digest(contents) == bundled ? .current : .outdated
    }

    /// The file type without following a link, or nil if nothing is there. An unreadable path counts as something else.
    private static func kind(_ url: URL) -> mode_t? {
        var info = stat()
        guard lstat(url.path, &info) == 0 else { return errno == ENOENT ? nil : 0 }
        return info.st_mode & S_IFMT
    }

    private static func digest(_ contents: [Data]) -> String {
        let hashes = contents.map { Data(SHA256.hash(data: $0)) }
        return SHA256.hash(data: hashes.reduce(Data(), +)).map { String(format: "%02x", $0) }.joined()
    }

    private static func rename(_ from: URL, _ to: URL, _ flag: Int32) throws {
        guard renamex_np(from.path, to.path, UInt32(flag)) == 0 else {
            throw errno == EEXIST || errno == ENOENT ? Failure.changed : POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }
}
