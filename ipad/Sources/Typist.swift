import UIKit

/// Takes keys and text. Input methods compose in here, and only what they finish goes on.
final class Typist: UITextView, UITextViewDelegate {
    enum Stroke {
        case key(Int, down: Bool, again: Bool, flags: Int)
        case text(String)
        case paste
        case reset
    }
    var send: (Stroke) -> Void = { _ in }
    /// What the bar holds for the next key, which types nothing then.
    var held = 0
    private var down: [UIKeyboardHIDUsage: Int] = [:]
    private var repeating: Timer?

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 1, height: 1), textContainer: nil)
        delegate = self
        alpha = 0.02
        autocorrectionType = .no
        autocapitalizationType = .none
        spellCheckingType = .no
        smartQuotesType = .no
        smartDashesType = .no
        smartInsertDeleteType = .no
        inlinePredictionType = .no
        inputAssistantItem.leadingBarButtonGroups = []
        inputAssistantItem.trailingBarButtonGroups = []
        NotificationCenter.default.addObserver(self, selector: #selector(leave), name: UIApplication.willResignActiveNotification, object: nil)
    }
    required init?(coder: NSCoder) { fatalError() }

    /// While a controller plays, the keyboard only comes if somebody asks for it. Some controllers
    /// also say that they are a keyboard, or press what has the focus.
    var playing = false { didSet { if playing, !oldValue { _ = resignFirstResponder() } } }
    private var wanted = false
    override var canBecomeFirstResponder: Bool { !playing || wanted }
    override var canBecomeFocused: Bool { false }
    func toggle() {
        if isFirstResponder { _ = resignFirstResponder(); return }
        wanted = true
        becomeFirstResponder()
        wanted = false
    }

    private var composing: Bool { markedTextRange != nil }

    override func insertText(_ text: String) {
        if composing { return super.insertText(text) }
        send(.text(text))
    }
    override func deleteBackward() {
        if composing { return super.deleteBackward() }
        tap(Keys.delete)
    }
    /// What an input method has finished is in the text view then.
    func textViewDidChange(_ textView: UITextView) {
        guard !composing, !text.isEmpty else { return }
        let done = text!
        text = ""
        send(.text(done))
    }
    override func paste(_ sender: Any?) {
        send(.paste)
    }
    /// Everything but pasting is up to the other computer, so its shortcuts get there. It
    /// may also have something to paste itself.
    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        action == #selector(paste(_:)) || action == #selector(press(_:))
    }
    private func tap(_ code: Int, _ flags: Int = 0) {
        send(.key(code, down: true, again: false, flags: flags))
        send(.key(code, down: false, again: false, flags: flags))
    }

    // MARK: A real keyboard

    /// iPadOS would take these for itself, to find something in here or to close the
    /// picture. It doesn't give up Command with Q, M and `, but the ⌘ in the bar has them.
    private static let taken: [UIKeyCommand] = {
        let keys: [(String, UIKeyModifierFlags)] = [
            ("e", .command), ("f", .command), ("g", .command), ("g", [.command, .shift]), ("f", [.command, .alternate]),
            (".", .command), (".", [.command, .shift]),
        ]
        return keys.map { input, flags in
            let command = UIKeyCommand(input: input, modifierFlags: flags, action: #selector(press(_:)))
            command.wantsPriorityOverSystemBehavior = true
            command.allowsAutomaticLocalization = false
            return command
        }
    }()
    override var keyCommands: [UIKeyCommand]? { composing ? nil : Self.taken }
    @objc private func press(_ command: UIKeyCommand) {
        guard let code = command.input?.first.flatMap(Keys.key)?.code else { return }
        tap(code, Keys.flags(command.modifierFlags))
    }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var rest = presses
        for press in presses {
            guard let key = press.key, !composing, let code = Keys.code(key) else { continue }
            let flags = Keys.flags(key.modifierFlags)
            let modifier = Keys.modifiers[key.keyCode] != nil
            let shortcut = (flags | held) & (Keys.control | Keys.command | Keys.option) != 0
            // Everything else types something, which may be up to an input method.
            guard modifier || shortcut || Keys.special[key.keyCode] != nil else { continue }
            // iPadOS only lets an app read the clipboard without a question if this comes
            // as its own command.
            if code == Keys.v, flags == Keys.command { continue }
            rest.remove(press)
            down[key.keyCode] = code
            send(.key(code, down: true, again: false, flags: flags))
            if !modifier { again(code, flags) }
        }
        if !rest.isEmpty { super.pressesBegan(rest, with: event) }
    }
    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var rest = presses
        for press in presses {
            guard let key = press.key, let code = down.removeValue(forKey: key.keyCode) else { continue }
            rest.remove(press)
            repeating?.invalidate()
            var flags = Keys.flags(key.modifierFlags)
            // The one that goes up may still be among them.
            switch key.keyCode {
            case .keyboardLeftShift, .keyboardRightShift: flags &= ~Keys.shift
            case .keyboardLeftControl, .keyboardRightControl: flags &= ~Keys.control
            case .keyboardLeftAlt, .keyboardRightAlt: flags &= ~Keys.option
            case .keyboardLeftGUI, .keyboardRightGUI: flags &= ~Keys.command
            default: break
            }
            send(.key(code, down: false, again: false, flags: flags))
        }
        if !rest.isEmpty { super.pressesEnded(rest, with: event) }
    }
    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) { pressesEnded(presses, with: event) }

    private func again(_ code: Int, _ flags: Int) {
        repeating?.invalidate()
        let timer = Timer(fire: Date(timeIntervalSinceNow: 0.4), interval: 0.035, repeats: true) { [weak self] _ in
            self?.send(.key(code, down: true, again: true, flags: flags))
        }
        RunLoop.main.add(timer, forMode: .common)
        repeating = timer
    }
    @objc private func leave() {
        repeating?.invalidate()
        guard !down.isEmpty else { return }
        down = [:]
        send(.reset)
    }
    override func resignFirstResponder() -> Bool {
        leave()
        return super.resignFirstResponder()
    }
}
