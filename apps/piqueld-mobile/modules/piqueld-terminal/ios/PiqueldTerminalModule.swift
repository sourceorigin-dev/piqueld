import ExpoModulesCore
import UIKit

struct TerminalOptions: Record {
    @Field var origin: URL?
    @Field var token: String?
    @Field var target: String = ""
    @Field var environment: String = ""
    @Field var service: String = ""
    @Field var command: [String] = []
    @Field var interactive = true

    func connection() throws -> URLRequest? {
        guard let origin else { return nil }
        guard var url = URLComponents(url: origin, resolvingAgainstBaseURL: false),
              url.scheme == "https", url.host != nil, url.user == nil, url.password == nil,
              let token, !token.isEmpty, !environment.isEmpty, !environment.contains("/"),
              environment != ".", environment != ".." else { throw URLError(.badURL) }
        url.scheme = "wss"
        url.path = "/api/v1/environments/\(environment)/exec"
        guard let endpoint = url.url else { throw URLError(.badURL) }
        var request = URLRequest(url: endpoint)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        return request
    }
}

public final class PiqueldTerminalModule: Module {
    public func definition() -> ModuleDefinition {
        Name("PiqueldTerminal")
        AsyncFunction("open") { (options: TerminalOptions, promise: Promise) throws in
            guard let presenter = self.appContext?.utilities?.currentViewController(),
                  presenter.presentedViewController == nil,
                  UIApplication.shared.applicationState == .active else {
                promise.reject("UNAVAILABLE", "Return to the environment and try again.")
                return
            }
            let controller = try TerminalController(options: options)
            controller.modalPresentationStyle = .fullScreen
            presenter.present(controller, animated: true) { promise.resolve() }
        }.runOnQueue(.main)
    }
}
