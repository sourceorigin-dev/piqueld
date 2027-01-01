import ExpoModulesCore
import SafariServices
import UIKit
import UniformTypeIdentifiers

public final class PiqueldSourcesModule: Module {
    private var github: GitHubReturn?
    private weak var browser: SFSafariViewController?
    private let dismissal = GitHubDismissal()
    private var picker: DeployKeyPicker?

    public func definition() -> ModuleDefinition {
        Name("PiqueldSources")
        AsyncFunction("prepareGitHub") { [self] (promise: Promise) throws in
            guard self.github == nil else {
                promise.reject("BUSY", "A GitHub connection is already in progress.")
                return
            }
            let flow = try GitHubReturn()
            self.github = flow
            flow.start { [weak self] result in
                switch result {
                case .success(let port): promise.resolve(port)
                case .failure(let error):
                    self?.github = nil
                    promise.reject("UNAVAILABLE", error.localizedDescription)
                }
            }
        }.runOnQueue(.main)
        AsyncFunction("openGitHub") { [self] (action: String, manifest: String, webhook: String?, promise: Promise) throws in
            guard let presenter = self.appContext?.utilities?.currentViewController(),
                  presenter.presentedViewController == nil, UIApplication.shared.applicationState == .active,
                  let flow = self.github else {
                promise.reject("UNAVAILABLE", "Return to Sources and try again.")
                return
            }
            let url = try flow.prepare(action: action, manifest: manifest, webhook: webhook) { [weak self] result in
                let complete: () -> Void = {
                    switch result {
                    case .success(let response): promise.resolve(response)
                    case .failure(let error) where (error as? URLError)?.code == .cancelled: promise.resolve(nil)
                    case .failure(let error): promise.reject("GITHUB", error.localizedDescription)
                    }
                }
                if let browser = self?.browser, !browser.isBeingDismissed {
                    browser.dismiss(animated: true, completion: complete)
                } else {
                    complete()
                }
                self?.browser = nil
            }
            let browser = SFSafariViewController(url: url)
            self.dismissal.cancel = { [weak flow] in flow?.stop() }
            browser.delegate = self.dismissal
            self.browser = browser
            presenter.present(browser, animated: true)
        }.runOnQueue(.main)
        AsyncFunction("closeGitHub") {
            self.github?.stop()
            self.github = nil
        }.runOnQueue(.main)
        AsyncFunction("chooseDeployKey") { [self] (promise: Promise) in
            guard let presenter = self.appContext?.utilities?.currentViewController(),
                  presenter.presentedViewController == nil, self.picker == nil,
                  UIApplication.shared.applicationState == .active else {
                promise.reject("UNAVAILABLE", "Return to Sources and try again.")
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

private final class GitHubDismissal: NSObject, SFSafariViewControllerDelegate {
    var cancel: (() -> Void)?

    func safariViewControllerDidFinish(_ controller: SFSafariViewController) {
        cancel?()
    }
}
