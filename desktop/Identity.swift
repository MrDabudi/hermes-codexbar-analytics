import CryptoKit
import Foundation
import LocalAuthentication
import WebKit

private func encoded(_ bytes: Data) -> String {
    bytes.base64EncodedString().replacingOccurrences(of: "+", with: "-")
        .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
}

private func decoded(_ text: String) -> Data? {
    var base64 = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    base64 += String(repeating: "=", count: (4 - base64.utf8.count % 4) % 4)
    guard let data = Data(base64Encoded: base64), encoded(data) == text else { return nil }
    return data
}

// В WebKit не попадают ни закрытый ключ, ни его зашифрованное представление.
@MainActor final class DesktopIdentity: NSObject, WKScriptMessageHandlerWithReply {
    static let name = "hermesIdentity"
    weak var web: WKWebView?
    private let service: Service
    private let origin: URL
    private let file: URL
    private var key: Key?
    private var pending: String?

    init(service: Service, origin: URL) throws {
        self.service = service
        self.origin = origin
        self.file = try service.identityFile(for: origin)
    }

    private enum Key {
        case device(SecureEnclave.P256.Signing.PrivateKey, Data)
        case temporary(P256.Signing.PrivateKey)

        var temporary: Bool {
            if case .temporary = self { return true }
            return false
        }

        var publicKey: String {
            switch self {
            case let .device(key, _): return encoded(key.publicKey.x963Representation)
            case let .temporary(key): return encoded(key.publicKey.x963Representation)
            }
        }

        func sign(_ data: Data) throws -> String {
            switch self {
            case let .device(key, _): return encoded(try key.signature(for: data).rawRepresentation)
            case let .temporary(key): return encoded(try key.signature(for: data).rawRepresentation)
            }
        }
    }

    private func sealedReference() throws -> Data? {
        let fd = open(file.path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
        if fd < 0 && errno == ENOENT { return nil }
        guard fd >= 0 else { throw DesktopError.storage }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? handle.close() }
        var info = stat()
        guard fstat(fd, &info) == 0, info.st_uid == getuid(), info.st_nlink == 1,
              info.st_mode & S_IFMT == S_IFREG, info.st_mode & 0o077 == 0,
              (1...4096).contains(info.st_size), let data = try handle.read(upToCount: 4097),
              data.count == info.st_size else { throw DesktopError.storage }
        return data
    }

    private func identity(create: Bool) throws -> Key? {
        if let key { return key }
        // Подтверждение новой привязки остаётся у confirm-owner. Подпись сама не показывает окон.
        let context = LAContext()
        context.interactionNotAllowed = true
        if let sealed = try sealedReference() {
            let saved = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: sealed, authenticationContext: context)
            return .device(saved, sealed)
        }
        guard create else { return nil }
        // Например, на виртуальном Mac без Secure Enclave не записываем программный ключ на диск.
        guard SecureEnclave.isAvailable else { return .temporary(P256.Signing.PrivateKey()) }
        guard let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                                                          .privateKeyUsage, nil) else { throw DesktopError.storage }
        let created = try SecureEnclave.P256.Signing.PrivateKey(accessControl: access, authenticationContext: context)
        let sealed = created.dataRepresentation
        try sealed.write(to: file, options: .withoutOverwriting)
        guard try sealedReference() == sealed else { throw DesktopError.storage }
        return .device(created, sealed)
    }

    // Подписываем только канонический вызов Trust::start для текущего адреса и выбранного действия.
    static func checkedChallenge(_ request: [String: String], origin: URL, purpose: String, publicKey: String) throws -> Data {
        guard request.count == 4, request["purpose"] == purpose, let id = request["id"],
              let phrase = request["phrase"], let text = request["challenge"], text.utf8.count <= 640 else {
            throw DesktopError.service
        }
        let now = Int(Date().timeIntervalSince1970)
        guard let data = decoded(text),
              let fields = try JSONSerialization.jsonObject(with: data) as? [Any], fields.count == 8,
              let instance = fields[1] as? String, let until = fields[6] as? Int, until > now, until <= now + 60,
              [instance, id].allSatisfy({ $0.utf8.count == 43 && decoded($0)?.count == 32 })
        else { throw DesktopError.service }
        let code: Any
        if purpose == "enroll", phrase.utf8.count == 14,
           phrase.range(of: "^[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}$", options: .regularExpression) != nil {
            code = phrase
        } else if purpose == "login", phrase.isEmpty { code = NSNull() }
        else { throw DesktopError.service }
        let expected: [Any] = ["HA2", instance, origin.absoluteString, purpose, id, publicKey, until, code]
        guard try JSONSerialization.data(withJSONObject: expected, options: .withoutEscapingSlashes) == data else {
            throw DesktopError.service
        }
        return data
    }

    private func respond(_ body: Any) throws -> Any {
        let purpose = pending
        pending = nil
        if let action = body as? String {
            if action == "forget" {
                defer { key = nil }
                if case let .device(_, sealed) = key {
                    guard try sealedReference() == sealed, unlink(file.path) == 0 else { throw DesktopError.storage }
                }
                return NSNull()
            }
            guard action == "login" || action == "enroll" else { throw DesktopError.service }
            key = try identity(create: action == "enroll")
            guard let key else { return NSNull() }
            pending = action
            return ["publicKey": key.publicKey, "temporary": key.temporary] as [String: Any]
        }
        guard let purpose, let key, let request = body as? [String: String] else { throw DesktopError.service }
        let data = try Self.checkedChallenge(request, origin: origin, purpose: purpose, publicKey: key.publicKey)
        return try key.sign(data)
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage,
                               replyHandler: @escaping (Any?, String?) -> Void) {
        let source = message.frameInfo.securityOrigin
        guard let web, web === message.webView, message.frameInfo.isMainFrame,
              message.name == Self.name, service.address == origin, let port = origin.port,
              let url = web.url, isLocalDashboard(url, port: port), source.protocol == "http",
              source.host == "127.0.0.1", source.port == port else {
            replyHandler(nil, "origin"); return
        }
        do { replyHandler(try respond(message.body), nil) }
        catch { replyHandler(nil, "identity") }
    }
}
