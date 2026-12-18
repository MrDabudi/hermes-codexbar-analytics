import Foundation
import LocalAuthentication

#if !AS_LIBRARY
@main
#endif
enum ConfirmOwner {
    static func main() {
        // В командной строке только короткая публичная фраза сверки; ключ браузера и токены не передаются.
        guard CommandLine.arguments.count == 2,
              CommandLine.arguments[1].range(of: "^[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}$", options: .regularExpression) != nil else { exit(2) }
        let context = LAContext()
        context.localizedCancelTitle = "Отменить"
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else { exit(3) }
        let reason = "Разрешить доступ к Hermes Analytics? Сверьте код в приложении или браузере: \(CommandLine.arguments[1]). Если не запрашивали доступ, отмените."
        DispatchQueue.main.asyncAfter(deadline: .now() + 50) { context.invalidate(); exit(4) }
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { ok, _ in
            exit(ok ? 0 : 1)
        }
        dispatchMain()
    }
}
