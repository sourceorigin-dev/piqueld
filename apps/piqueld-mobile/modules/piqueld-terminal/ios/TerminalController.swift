import UIKit

final class TerminalController: UIViewController {
    private let options: TerminalOptions
    private let request: URLRequest?
    private let viewport = UIView()
    private let heading = UILabel()
    private let detail = UILabel()
    private let menu = UIButton(type: .system)
    private let keyboard = UIButton(type: .system)
    private var sessions = [TerminalSession]()
    private var current: TerminalSession?
    private var count = 0
    private let fontKey = "terminalFontSize"
    private var fontSize: CGFloat = 13

    init(options: TerminalOptions) throws {
        self.options = options
        request = try options.connection()
        super.init(nibName: nil, bundle: nil)
        let saved = UserDefaults.standard.integer(forKey: fontKey)
        if (9...22).contains(saved) { fontSize = CGFloat(saved) }
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        overrideUserInterfaceStyle = .dark
        view.backgroundColor = .black
        let close = UIButton(type: .system)
        close.addAction(UIAction { [weak self] _ in self?.confirmClose(all: true) }, for: .touchUpInside)
        keyboard.addAction(UIAction { [weak self] _ in
            guard let screen = self?.current?.screen else { return }
            if screen.isFirstResponder {
                _ = screen.resignFirstResponder()
            } else {
                _ = screen.becomeFirstResponder()
            }
        }, for: .touchUpInside)
        menu.showsMenuAsPrimaryAction = true
        for (button, symbol, label) in [(close, "chevron.left", "Back to environment"),
                                        (keyboard, "keyboard", "Toggle keyboard"),
                                        (menu, "ellipsis.circle", "Terminal options")] {
            button.setImage(UIImage(systemName: symbol), for: .normal)
            button.tintColor = .white
            button.accessibilityLabel = label
            button.widthAnchor.constraint(equalToConstant: 44).isActive = true
        }
        heading.font = .preferredFont(forTextStyle: .headline)
        heading.adjustsFontForContentSizeCategory = true
        heading.lineBreakMode = .byTruncatingMiddle
        detail.font = .preferredFont(forTextStyle: .caption1)
        detail.adjustsFontForContentSizeCategory = true
        detail.numberOfLines = 2
        let labels = UIStackView(arrangedSubviews: [heading, detail])
        labels.axis = .vertical
        labels.spacing = 2
        let bar = UIStackView(arrangedSubviews: [close, labels, keyboard, menu])
        bar.alignment = .center
        let divider = UIView()
        divider.backgroundColor = .separator
        for item in [bar, divider, viewport] {
            view.addSubview(item)
            item.translatesAutoresizingMaskIntoConstraints = false
        }
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            bar.topAnchor.constraint(equalTo: safe.topAnchor),
            bar.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
            bar.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -5),
            bar.heightAnchor.constraint(greaterThanOrEqualToConstant: 54),
            divider.topAnchor.constraint(equalTo: bar.bottomAnchor, constant: 2),
            divider.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            divider.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            divider.heightAnchor.constraint(equalToConstant: 0.5),
            viewport.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 8),
            viewport.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -6),
            viewport.topAnchor.constraint(equalTo: divider.bottomAnchor, constant: 9),
            viewport.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
        ])
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(obscure), name: UIApplication.willResignActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(reveal), name: UIApplication.didBecomeActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(closeAll), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if count == 0 { addSession() }
    }

    @objc private func obscure() { viewport.isHidden = true }
    @objc private func reveal() { viewport.isHidden = false }

    private func addSession() {
        count += 1
        let session = TerminalSession(number: count, interactive: options.interactive, fontSize: fontSize)
        sessions.append(session)
        session.changed = { [weak self] in self?.refresh() }
        select(session)
        session.start(options, request: request)
        refresh()
    }

    private func select(_ session: TerminalSession) {
        current?.screen.removeFromSuperview()
        current = session
        let screen = session.screen
        screen.frame = viewport.bounds
        screen.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        viewport.addSubview(screen)
        screen.layoutIfNeeded()
        if options.interactive && !session.ended { _ = screen.becomeFirstResponder() }
        refresh()
    }

    private func refresh() {
        guard let current else { return }
        heading.text = "\(options.service)   #\(current.number)"
        detail.text = "\(options.target)  ·  \(current.status)"
        detail.textColor = current.ended ? .systemOrange : .secondaryLabel
        keyboard.isHidden = current.ended || !options.interactive
        let items = sessions.map { session in
            UIAction(title: "Terminal \(session.number)", subtitle: session.status,
                     state: session === current ? .on : .off) { [weak self, weak session] _ in
                if let session { self?.select(session) }
            }
        }
        let add = UIAction(title: "New terminal", image: UIImage(systemName: "plus"),
                           attributes: sessions.count >= 6 ? .disabled : []) { [weak self] _ in
            guard let self else { return }
            if self.request == nil { return self.addSession() }
            let alert = UIAlertController(title: "Run again in \(self.options.service)?",
                                          message: self.options.command.joined(separator: " "), preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            alert.addAction(UIAlertAction(title: "Run", style: .default) { [weak self] _ in self?.addSession() })
            self.present(alert, animated: true)
        }
        let sizes = [-1, 1].map { delta in
            let size = Int(fontSize) + delta
            return UIAction(title: delta < 0 ? "Smaller text" : "Larger text",
                            image: UIImage(systemName: delta < 0 ? "textformat.size.smaller" : "textformat.size.larger"),
                            attributes: (9...22).contains(size) ? [] : .disabled) { [weak self] _ in
                guard let self else { return }
                self.fontSize = CGFloat(size)
                UserDefaults.standard.set(size, forKey: self.fontKey)
                for session in self.sessions {
                    session.screen.font = .monospacedSystemFont(ofSize: self.fontSize, weight: .regular)
                }
                self.refresh()
            }
        }
        let close = UIAction(title: "Close terminal", image: UIImage(systemName: "xmark.circle"),
                             attributes: .destructive) { [weak self] _ in self?.confirmClose(all: false) }
        menu.menu = UIMenu(children: [
            UIMenu(options: .displayInline, children: items + [add]),
            UIMenu(title: "Text · \(Int(fontSize)) pt", options: .displayInline, children: sizes), close
        ])
    }

    private func confirmClose(all: Bool) {
        let closing = all ? sessions : [current].compactMap { $0 }
        let close = { [weak self] in
            guard let self else { return }
            if all || self.sessions.count == 1 { return self.closeAll() }
            self.current?.finish("Closed")
            self.sessions.removeAll { $0 === self.current }
            if let previous = self.sessions.last { self.select(previous) }
        }
        guard request != nil, closing.contains(where: { !$0.ended }) else { return close() }
        let alert = UIAlertController(title: closing.count > 1 ? "Close all terminals?" : "Close terminal?",
                                      message: "Output will be lost. A running command may continue in its container.",
                                      preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Keep open", style: .cancel))
        alert.addAction(UIAlertAction(title: "Close", style: .destructive) { _ in close() })
        present(alert, animated: true)
    }

    @objc private func closeAll() {
        for session in sessions { session.finish("Closed") }
        presentingViewController?.dismiss(animated: UIApplication.shared.applicationState == .active)
    }
}
