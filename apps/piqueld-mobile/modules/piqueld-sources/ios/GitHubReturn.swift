import Foundation
import Network

final class GitHubReturn {
    private let listener: NWListener
    private let path = "/" + UUID().uuidString
    private var page: String?
    private var state: String?
    private var ready: ((Result<Int, Error>) -> Void)?
    private var finished: ((Result<[String: String], Error>) -> Void)?
    private var clients = [NWConnection]()

    init() throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
    }

    func start(_ ready: @escaping (Result<Int, Error>) -> Void) {
        self.ready = ready
        listener.stateUpdateHandler = { [weak self] status in
            guard let self else { return }
            switch status {
            case .ready:
                guard let port = self.listener.port else { return self.stop() }
                self.ready?(.success(Int(port.rawValue)))
                self.ready = nil
            case .failed(let error): self.stop(error)
            default: break
            }
        }
        listener.newConnectionHandler = { [weak self] client in
            guard let self, self.clients.count < 8, self.page != nil else { return client.cancel() }
            self.clients.append(client)
            client.start(queue: .main)
            self.receive(client, Data())
            DispatchQueue.main.asyncAfter(deadline: .now() + 10) { [weak self, weak client] in
                if let client { self?.close(client) }
            }
        }
        listener.start(queue: .main)
        DispatchQueue.main.asyncAfter(deadline: .now() + 900) { [weak self] in self?.stop(URLError(.timedOut)) }
    }

    func prepare(action: String, manifest: String, webhook: String? = nil,
                 finished: @escaping (Result<[String: String], Error>) -> Void) throws -> URL {
        guard let port = listener.port, page == nil,
              action.range(of: #"^https://github\.com/(organizations/[A-Za-z0-9-]+/)?settings/apps/new\?state=[a-f0-9]{32}$"#, options: .regularExpression) != nil,
              let settings = try JSONSerialization.jsonObject(with: Data(manifest.utf8)) as? [String: Any],
              settings["public"] as? Bool == false,
              settings["default_permissions"] as? [String: String] == ["contents": "read", "metadata": "read"],
              (settings["hook_attributes"] as? [String: Any])?["url"] as? String == webhook,
              settings["redirect_url"] as? String == "http://127.0.0.1:\(port.rawValue)/callback",
              let url = URL(string: "http://127.0.0.1:\(port.rawValue)\(path)") else {
            throw URLError(.badServerResponse)
        }
        let escaped = manifest.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "\"", with: "&quot;").replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
        state = String(action.suffix(32))
        page = """
        <!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">
        <title>piqueld</title><form method="post" action="\(action)">
        <input type="hidden" name="manifest" value="\(escaped)">
        <button>Continue to GitHub</button></form><script>document.forms[0].submit()</script>
        """
        self.finished = finished
        return url
    }

    private func receive(_ client: NWConnection, _ prior: Data) {
        client.receive(minimumIncompleteLength: 1, maximumLength: 8192) { [weak self] chunk, _, ended, error in
            guard let self else { return client.cancel() }
            guard let chunk, error == nil, prior.count + chunk.count <= 16384 else { return self.close(client) }
            let data = prior + chunk
            guard let end = data.range(of: Data("\r\n\r\n".utf8)) else {
                if ended { self.close(client) } else { self.receive(client, data) }
                return
            }
            let headers = String(decoding: data[..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
            guard let port = self.listener.port,
                  headers.contains(where: { $0.lowercased() == "host: 127.0.0.1:\(port.rawValue)" }),
                  let line = headers.first?.split(separator: " "), line.count == 3, line[0] == "GET" else {
                return self.close(client)
            }
            let target = String(line[1])
            if target == self.path, let page = self.page {
                self.reply(client, page)
            } else if let result = self.callback(target) {
                let finished = self.finished
                self.finished = nil
                self.clients.removeAll { $0 === client }
                self.reply(client, "Return to piqueld to choose repositories.")
                self.stop()
                finished?(.success(result))
            } else {
                self.reply(client, "Return to piqueld and try again.", status: "400 Bad Request")
            }
        }
    }

    private func callback(_ target: String) -> [String: String]? {
        guard target.hasPrefix("/callback?"), let items = URLComponents(string: target)?.queryItems,
              items.count == 2, let state, items.first(where: { $0.name == "state" })?.value == state,
              let code = items.first(where: { $0.name == "code" })?.value,
              code.range(of: #"^[A-Za-z0-9_-]+$"#, options: .regularExpression) != nil else { return nil }
        return ["state": state, "code": code]
    }

    private func reply(_ client: NWConnection, _ body: String, status: String = "200 OK") {
        let headers = ["HTTP/1.1 " + status, "Content-Type: text/html; charset=utf-8", "Cache-Control: no-store",
                       "Referrer-Policy: no-referrer", "X-Frame-Options: DENY", "Connection: close",
                       "Content-Length: \(body.utf8.count)", "", ""].joined(separator: "\r\n")
        client.send(content: Data((headers + body).utf8), completion: .contentProcessed { [weak self] _ in
            self?.clients.removeAll { $0 === client }
            client.cancel()
        })
    }

    private func close(_ client: NWConnection) {
        clients.removeAll { $0 === client }
        client.cancel()
    }

    func stop(_ error: Error = URLError(.cancelled)) {
        listener.cancel()
        clients.forEach { $0.cancel() }
        clients.removeAll()
        page = nil
        state = nil
        let start = ready
        let end = finished
        ready = nil
        finished = nil
        start?(.failure(error))
        end?(.failure(error))
    }
}
