import AuthenticationServices
import ExpoModulesCore

private struct Enrollment: Record {
    @Field var origin: String = ""
    @Field var name: String = ""
    @Field var user: String?
    @Field var token: String?
    @Field var invitation: String?
    @Field var username: String = ""
    @Field var displayName: String = ""
}

public final class PiqueldPasskeysModule: Module {
    private var busy = false

    public func definition() -> ModuleDefinition {
        Name("PiqueldPasskeys")
        AsyncFunction("register") { (input: Enrollment, promise: Promise) in
            guard !self.busy, let anchor = self.appContext?.utilities?.currentViewController()?.view.window else {
                return promise.reject("UNAVAILABLE", "Wait for the current prompt to close and try again.")
            }
            self.busy = true
            Task { @MainActor in
                defer { self.busy = false }
                do {
                    let result = try await Registration(anchor: anchor).register(input)
                    promise.resolve(result)
                } catch let error as ASAuthorizationError where error.code == .canceled {
                    promise.resolve(nil)
                } catch {
                    promise.reject("REGISTRATION", error.localizedDescription)
                }
            }
        }.runOnQueue(.main)
    }
}

private struct RegistrationFailure: LocalizedError, Decodable {
    let message: String
    var errorDescription: String? { message }
}

private extension Data {
    init(webAuthn value: String) throws {
        var base64 = value.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while base64.count % 4 != 0 { base64 += "=" }
        guard let data = Data(base64Encoded: base64), !data.isEmpty else { throw URLError(.cannotDecodeContentData) }
        self = data
    }

    var webAuthn: String {
        base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }
}

private struct Ceremony: Decodable {
    struct Options: Decodable {
        struct Key: Decodable {
            struct Identifier: Decodable { let id: String }
            struct User: Decodable { let id: String, name: String, displayName: String }
            let rp: Identifier
            let user: User
            let challenge: String
            let excludeCredentials: [Identifier]?
        }
        let publicKey: Key
    }
    let id: String
    let options: Options
}

private final class SameOrigin: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

@MainActor
private final class Registration: NSObject, ASAuthorizationControllerDelegate,
                                  ASAuthorizationControllerPresentationContextProviding {
    private let anchor: UIWindow
    private var continuation: CheckedContinuation<ASAuthorizationPlatformPublicKeyCredentialRegistration, Error>?
    private var controller: ASAuthorizationController?

    init(anchor: UIWindow) { self.anchor = anchor }

    func register(_ input: Enrollment) async throws -> [String: String] {
        guard let url = URL(string: input.origin), url.scheme == "https", let host = url.host,
              url.user == nil, url.password == nil, url.path.isEmpty, url.query == nil, url.fragment == nil,
              (input.user == nil) == (input.token == nil), (input.user == nil) != (input.invitation == nil)
        else { throw URLError(.badURL) }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        configuration.timeoutIntervalForRequest = 20
        let session = URLSession(configuration: configuration, delegate: SameOrigin(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        func post(_ action: String, _ body: [String: Any]) async throws -> Data {
            var request = URLRequest(url: url.appendingPathComponent("api/v1/auth/" + action))
            request.httpMethod = "POST"
            request.setValue(input.origin, forHTTPHeaderField: "Origin")
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            if let token = input.token { request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization") }
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
            let (data, response) = try await session.data(for: request)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else {
                if let failure = try? JSONDecoder().decode(RegistrationFailure.self, from: data) { throw failure }
                throw URLError(.badServerResponse)
            }
            return data
        }

        var start = ["passkey_name": input.name, "username": input.username, "display_name": input.displayName]
        start["user_id"] = input.user
        start["invitation"] = input.invitation
        let data = try await post("register/start", start)
        let ceremony = try JSONDecoder().decode(Ceremony.self, from: data)
        let key = ceremony.options.publicKey
        let userID = try Data(webAuthn: key.user.id)
        guard key.rp.id.lowercased() == host.lowercased(),
              input.user == nil || userID == Data((input.user ?? "").utf8),
              anchor.isKeyWindow, UIApplication.shared.applicationState == .active
        else { throw RegistrationFailure(message: "Check the dashboard address and account before trying again.") }
        let provider = ASAuthorizationPlatformPublicKeyCredentialProvider(relyingPartyIdentifier: host)
        let request = provider.createCredentialRegistrationRequest(
            challenge: try Data(webAuthn: key.challenge), name: key.user.name, userID: userID)
        request.displayName = key.user.displayName
        request.userVerificationPreference = .required
        if let excluded = key.excludeCredentials, !excluded.isEmpty {
            guard #available(iOS 17.4, *) else {
                throw RegistrationFailure(message: "Use the dashboard or update iOS to add another passkey.")
            }
            request.excludedCredentials = try excluded.map {
                ASAuthorizationPlatformPublicKeyCredentialDescriptor(credentialID: try Data(webAuthn: $0.id))
            }
        }
        let credential = try await createCredential(request)
        guard let attestation = credential.rawAttestationObject else { throw URLError(.cannotDecodeContentData) }
        let id = credential.credentialID.webAuthn
        let payload: [String: Any] = [
            "id": id, "rawId": id, "type": "public-key", "extensions": [String: String](),
            "response": ["attestationObject": attestation.webAuthn, "clientDataJSON": credential.rawClientDataJSON.webAuthn,
                         "transports": ["internal"]]
        ]
        let finish = try await post("register/finish", ["id": ceremony.id, "credential": payload])
        var result = ["username": key.user.name]
        if input.invitation != nil {
            do { _ = try await post("logout", [:]) }
            catch { result["warning"] = "Couldn’t confirm sign-out. Review sessions under Accounts." }
        }
        struct Account: Decodable { let id: String }
        let account = try JSONDecoder().decode(Account.self, from: finish)
        guard userID == Data(account.id.utf8) else { throw URLError(.badServerResponse) }
        return result
    }

    private func createCredential(_ request: ASAuthorizationRequest) async throws
        -> ASAuthorizationPlatformPublicKeyCredentialRegistration {
        try await withCheckedThrowingContinuation { continuation in
            self.continuation = continuation
            let controller = ASAuthorizationController(authorizationRequests: [request])
            self.controller = controller
            controller.presentationContextProvider = self
            controller.delegate = self
            controller.performRequests()
        }
    }

    func presentationAnchor(for controller: ASAuthorizationController) -> ASPresentationAnchor { anchor }

    func authorizationController(controller: ASAuthorizationController, didCompleteWithAuthorization authorization: ASAuthorization) {
        defer { continuation = nil; self.controller = nil }
        guard let registration = authorization.credential as? ASAuthorizationPlatformPublicKeyCredentialRegistration else {
            continuation?.resume(throwing: URLError(.cannotDecodeContentData))
            return
        }
        continuation?.resume(returning: registration)
    }

    func authorizationController(controller: ASAuthorizationController, didCompleteWithError error: Error) {
        continuation?.resume(throwing: error)
        continuation = nil
        self.controller = nil
    }
}
