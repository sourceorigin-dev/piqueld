import SwiftTerm
import UIKit

final class TerminalKeys: UIInputView {
    private weak var screen: TerminalView?
    private var repeatKey: Timer?
    private let ctrl = UIButton(type: .custom)
    private let alt = UIButton(type: .custom)

    init(screen: TerminalView) {
        self.screen = screen
        super.init(frame: CGRect(x: 0, y: 0, width: 390, height: 54), inputViewStyle: .keyboard)
        overrideUserInterfaceStyle = .dark
        autoresizingMask = .flexibleWidth
        let strip = UIStackView()
        strip.spacing = 4
        let scroll = UIScrollView()
        scroll.showsHorizontalScrollIndicator = false
        scroll.delaysContentTouches = false
        scroll.addSubview(strip)
        let dismiss = button(symbol: "keyboard.chevron.compact.down", label: "Hide keyboard") { screen in
            _ = screen.resignFirstResponder()
        }
        let paste = button(symbol: "doc.on.clipboard", label: "Paste") { $0.paste(nil) }
        let row = UIStackView(arrangedSubviews: [scroll, paste, dismiss])
        row.spacing = 5
        addSubview(row)
        row.translatesAutoresizingMaskIntoConstraints = false
        strip.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: safeAreaLayoutGuide.leadingAnchor, constant: 5),
            row.trailingAnchor.constraint(equalTo: safeAreaLayoutGuide.trailingAnchor, constant: -5),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 7),
            row.heightAnchor.constraint(equalToConstant: 40),
            strip.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            strip.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            strip.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            strip.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            strip.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor)
        ])
        for (name, code) in [("up", "A"), ("down", "B"), ("left", "D"), ("right", "C")] {
            let key = button(symbol: "arrow." + name, label: "Arrow " + name, repeatable: true) { terminal in
                let prefix = terminal.getTerminal().applicationCursor ? "O" : "["
                terminal.send(txt: "\u{1b}" + prefix + code)
            }
            strip.addArrangedSubview(key)
        }
        strip.addArrangedSubview(button(label: "esc") { $0.send([27]) })
        strip.addArrangedSubview(button(ctrl, label: "ctrl") { terminal in
            terminal.metaModifier = false
            terminal.controlModifier.toggle()
        })
        strip.addArrangedSubview(button(alt, label: "alt") { terminal in
            terminal.controlModifier = false
            terminal.metaModifier.toggle()
        })
        strip.addArrangedSubview(button(label: "tab") { $0.send([9]) })
        strip.addArrangedSubview(button(label: "clear") { terminal in
            terminal.getTerminal().clearScrollback()
            terminal.feed(text: "\u{1b}[2J\u{1b}[H")
        })
        for text in ["~", "|", "/", "-", "_", ":", "$", "&"] {
            strip.addArrangedSubview(button(label: text) { $0.insertText(text) })
        }
        for name in [Notification.Name.terminalViewControlModifierReset, .terminalViewMetaModifierReset] {
            NotificationCenter.default.addObserver(self, selector: #selector(refresh), name: name, object: screen)
        }
    }

    required init?(coder: NSCoder) { nil }

    @objc private func refresh() {
        ctrl.isSelected = screen?.controlModifier == true
        alt.isSelected = screen?.metaModifier == true
    }

    private func button(_ key: UIButton = UIButton(type: .custom), symbol: String? = nil,
                        label: String, repeatable: Bool = false,
                        action: @escaping (TerminalView) -> Void) -> UIButton {
        key.accessibilityLabel = label
        key.widthAnchor.constraint(equalToConstant: symbol == nil && label.count > 1 ? 52 : 42).isActive = true
        var style = UIButton.Configuration.filled()
        style.cornerStyle = .capsule
        style.preferredSymbolConfigurationForImage = .init(pointSize: 15, weight: .medium)
        style.contentInsets = .init(top: 0, leading: 2, bottom: 0, trailing: 2)
        style.baseForegroundColor = .white
        style.baseBackgroundColor = UIColor(white: 0.22, alpha: 1)
        if let symbol {
            style.image = UIImage(systemName: symbol)
        } else {
            style.attributedTitle = AttributedString(label, attributes: AttributeContainer([
                .font: UIFont.monospacedSystemFont(ofSize: 14, weight: .semibold)
            ]))
        }
        key.configuration = style
        key.configurationUpdateHandler = { key in
            key.configuration?.baseBackgroundColor = key.isSelected ? .systemBlue : UIColor(white: 0.22, alpha: 1)
        }
        key.addAction(UIAction { [weak self, weak key] _ in
            guard let self, let screen = self.screen else { return }
            UISelectionFeedbackGenerator().selectionChanged()
            action(screen)
            self.refresh()
            if repeatable {
                self.repeatKey?.invalidate()
                let timer = Timer(timeInterval: 0.08, repeats: true) { [weak screen, weak key] timer in
                    guard let screen, key?.isHighlighted == true, screen.isFirstResponder else {
                        return timer.invalidate()
                    }
                    action(screen)
                }
                timer.fireDate = Date(timeIntervalSinceNow: 0.36)
                RunLoop.main.add(timer, forMode: .common)
                self.repeatKey = timer
            }
        }, for: repeatable ? .touchDown : .touchUpInside)
        return key
    }
}
