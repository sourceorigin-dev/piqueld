import ExpoModulesCore
import UIKit
import UniformTypeIdentifiers

public final class PiqueldSourcesModule: Module {
    private var picker: DeployKeyPicker?

    public func definition() -> ModuleDefinition {
        Name("PiqueldSources")
        AsyncFunction("chooseDeployKey") { [self] (promise: Promise) in
            guard let presenter = self.appContext?.utilities?.currentViewController(),
                  presenter.presentedViewController == nil, self.picker == nil,
                  UIApplication.shared.applicationState == .active else {
                promise.reject("UNAVAILABLE", "Return to piqueld and try again.")
                return
            }
            let picker = DeployKeyPicker { [weak self] result in
                self?.picker = nil
                switch result {
                case .success(let key): promise.resolve(key)
                case .failure: promise.reject("KEY", "Choose a readable OpenSSH private key without a passphrase.")
                }
            }
            self.picker = picker
            let controller = UIDocumentPickerViewController(forOpeningContentTypes: [.data], asCopy: false)
            controller.delegate = picker
            presenter.present(controller, animated: true)
        }.runOnQueue(.main)
    }
}

private final class DeployKeyPicker: NSObject, UIDocumentPickerDelegate {
    let finish: (Result<String?, Error>) -> Void

    init(finish: @escaping (Result<String?, Error>) -> Void) {
        self.finish = finish
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        finish(.success(nil))
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let url = urls.first, url.isFileURL else { return finish(.success(nil)) }
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result<String?, Error> {
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                let handle = try FileHandle(forReadingFrom: url)
                defer { handle.closeFile() }
                guard let data = try handle.read(upToCount: 65537), data.count <= 65536,
                      let text = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                      text.hasPrefix("-----BEGIN OPENSSH PRIVATE KEY-----\n"),
                      text.hasSuffix("\n-----END OPENSSH PRIVATE KEY-----") else {
                    throw CocoaError(.fileReadCorruptFile)
                }
                return text + "\n"
            }
            DispatchQueue.main.async { self.finish(result) }
        }
    }
}
