import Foundation
import SwiftTerm
import UIKit

private final class NoRedirect: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

final class TerminalScreen: TerminalView {
    var acceptsKeys = true
    override var canBecomeFirstResponder: Bool { acceptsKeys }
}

final class TerminalSession: NSObject, TerminalViewDelegate {
    let screen = TerminalScreen(frame: .zero)
    let number: Int
    var changed: (() -> Void)?
    private(set) var status = "Connecting…"
    private(set) var ended = false
    private let interactive: Bool
    private var network: URLSession?
    private var socket: URLSessionWebSocketTask?
    private var ready = false
    private var pending = [Data]()
    private var queuedBytes = 0
    private var sampleLine = ""
    private let limit = 1 << 20

    init(number: Int, interactive: Bool, fontSize: CGFloat) {
        self.number = number
        self.interactive = interactive
        super.init()
        screen.acceptsKeys = interactive
        screen.font = .monospacedSystemFont(ofSize: fontSize, weight: .regular)
        screen.nativeBackgroundColor = .black
        screen.nativeForegroundColor = UIColor(white: 0.9, alpha: 1)
        screen.keyboardAppearance = .dark
        screen.inputAccessoryView = interactive ? TerminalKeys(screen: screen) : nil
        screen.terminalDelegate = self
        #if targetEnvironment(simulator) && PIQUELD_UI_TESTS
        screen.getTerminal().setCursorStyle(.steadyBlock)
        #endif
    }

    func start(_ options: TerminalOptions, request: URLRequest?) {
        screen.accessibilityLabel = "Terminal \(number), \(options.service)"
        guard let request else {
            status = "Sample"
            screen.feed(text: "\u{1b}[1;36m\(options.service)\u{1b}[0m  ·  Offline terminal\r\n")
            if interactive {
                screen.feed(text: "Try help, status or exit.\r\n\r\n$ ")
            } else {
                screen.feed(text: "Sample only. No command was sent.\r\n")
                finish("Exited · 0")
            }
            return
        }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        let network = URLSession(configuration: configuration, delegate: NoRedirect(), delegateQueue: .main)
        self.network = network
        let socket = network.webSocketTask(with: request)
        self.socket = socket
        socket.maximumMessageSize = limit
        let tty = screen.getTerminal()
        var body: [String: Any] = ["service": options.service, "command": options.command, "stdin": interactive]
        if interactive { body["tty"] = ["width": tty.cols, "height": tty.rows] }
        do {
            let data = try JSONSerialization.data(withJSONObject: body)
            guard data.count <= limit else { return finish("Command too long") }
            socket.resume()
            socket.send(.string(String(decoding: data, as: UTF8.self))) { [weak self] error in
                DispatchQueue.main.async {
                    guard let self, !self.ended else { return }
                    if let error { return self.finish(error.localizedDescription) }
                    self.ready = true
                    self.status = self.interactive ? "Connected" : "Running"
                    self.changed?()
                    self.receive()
                    self.flush()
                }
            }
        } catch { finish(error.localizedDescription) }
    }

    deinit {
        network?.invalidateAndCancel()
    }

    private func receive() {
        socket?.receive { [weak self] result in
            DispatchQueue.main.async {
                guard let self, !self.ended else { return }
                do {
                    guard case .data(let data) = try result.get() else { return self.finish("Unexpected message") }
                    switch data.first {
                    case 1, 2:
                        self.screen.feed(byteArray: Array(data.dropFirst())[...])
                        self.receive()
                    case 3 where data.count == 9:
                        let code = data.dropFirst().reduce(Int64(0)) { ($0 << 8) | Int64($1) }
                        self.finish("Exited · \(code)")
                    case 4 where data.count > 3:
                        struct Failure: Decodable { let message: String }
                        self.finish(try JSONDecoder().decode(Failure.self, from: data.dropFirst(3)).message)
                    default: self.finish("Invalid terminal frame")
                    }
                } catch { self.finish(error.localizedDescription) }
            }
        }
    }

    private func enqueue(_ frame: Data) {
        guard !ended, interactive, socket != nil else { return }
        guard queuedBytes + frame.count <= limit else { return finish("Input queue full") }
        queuedBytes += frame.count
        pending.append(frame)
        if pending.count == 1, ready { flush() }
    }

    private func flush() {
        guard let frame = pending.first else { return }
        socket?.send(.data(frame)) { [weak self] error in
            DispatchQueue.main.async {
                guard let self, !self.ended else { return }
                if let error { return self.finish(error.localizedDescription) }
                self.queuedBytes -= self.pending.removeFirst().count
                self.flush()
            }
        }
    }

    func finish(_ message: String) {
        guard !ended else { return }
        ended = true
        status = message
        socket?.cancel(with: .goingAway, reason: nil)
        network?.invalidateAndCancel()
        socket = nil
        network = nil
        pending.removeAll()
        screen.acceptsKeys = false
        _ = screen.resignFirstResponder()
        screen.inputAccessoryView = nil
        changed?()
    }

    func send(source: TerminalView, data: ArraySlice<UInt8>) {
        guard !ended, interactive else { return }
        if socket == nil {
            sampleInput(data)
        } else {
            enqueue(Data([1]) + Data(data))
        }
    }

    func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {
        guard newCols > 0, newRows > 0 else { return }
        let size = [newCols, newRows].flatMap { [UInt8(clamping: $0 >> 8), UInt8(truncatingIfNeeded: $0)] }
        enqueue(Data([3] + size))
    }

    private func sampleInput(_ data: ArraySlice<UInt8>) {
        guard data.first != 27 else { return }
        for char in String(decoding: data, as: UTF8.self) {
            switch char {
            case "\r", "\n":
                screen.feed(text: "\r\n")
                switch sampleLine {
                case "exit": return finish("Exited · 0")
                case "help": screen.feed(text: "status   Show a sample health check\r\nexit     End this session\r\n")
                case "status": screen.feed(text: "\u{1b}[32m●\u{1b}[0m  HTTP 200   18 ms\r\n")
                case "": break
                default: screen.feed(text: "Offline sample. Type help.\r\n")
                }
                sampleLine = ""
                screen.feed(text: "$ ")
            case "\u{3}":
                sampleLine = ""
                screen.feed(text: "^C\r\n$ ")
            case "\u{7f}", "\u{8}":
                if !sampleLine.isEmpty {
                    sampleLine.removeLast()
                    screen.feed(text: "\u{8} \u{8}")
                }
            default:
                if char.isASCII, char >= " ", sampleLine.utf8.count < 256 {
                    sampleLine.append(char)
                    screen.feed(text: String(char))
                }
            }
        }
    }

    func bell(source: TerminalView) { UIImpactFeedbackGenerator(style: .light).impactOccurred() }
    func setTerminalTitle(source: TerminalView, title: String) {}
    func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
    func scrolled(source: TerminalView, position: Double) {}
    func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {}
    func clipboardCopy(source: TerminalView, content: Data) {}
    func clipboardRead(source: TerminalView) -> Data? { nil }
    func iTermContent(source: TerminalView, content: ArraySlice<UInt8>) {}
    func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
}
