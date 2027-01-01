
import Foundation

/// Block the sample's Expo fetch requests before they leave the simulator.
private final class SampleNetwork: URLProtocol {
    private static let audit = URL.documentsDirectory.appending(path: "sample-network")

    @MainActor static func install() {
        guard ProcessInfo.processInfo.environment["PIQUELD_SAMPLE"] == "1" else { return }
        record("armed")
        ExpoFetchCustomExtension.setCustomURLSessionConfigurationProvider {
            let config = URLSessionConfiguration.default
            config.protocolClasses = [SampleNetwork.self]
            return config
        }
    }

    private static func record(_ state: String) {
        do {
            try state.write(to: audit, atomically: true, encoding: .utf8)
        } catch {
            fatalError("Cannot record sample network activity: \(error)")
        }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.record("blocked")
        client?.urlProtocol(self, didFailWithError: URLError(.notConnectedToInternet))
    }

    override func stopLoading() {}
}
