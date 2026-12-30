import AVFoundation
import GameController
import SwiftUI

/// What to open. The words are those of a request to the host.
struct Target: Identifiable, Hashable {
    let id = UUID()
    let machine: Machine
    let request: String
    let title: String
    /// Whether it takes the size that it has here. The screen of somebody else doesn't.
    var follows = true
}

/// How a stream is doing, for the bar above it.
@Observable
final class Status {
    var note: String? = "Connecting…"
    var failed = false
    var way = ""
    var milliseconds: Double?
    /// What the window is called now, if the host has said so.
    var title: String?
    /// The keys that the bar holds and the shortcuts that close things there, once there is
    /// something to press them for.
    var holding: [(name: String, flag: Int)] = []
    var closing: [Keys.Shortcut] = []
    @ObservationIgnored var press: (Keys.Shortcut) -> Void = { _ in }
    /// Something that the user should know for a moment.
    private(set) var news: String?
    func tell(_ text: String) {
        news = text
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in
            if self?.news == text { self?.news = nil }
        }
    }
}

struct Portal: View {
    let target: Target
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Environment(\.horizontalSizeClass) private var width
    @Environment(\.verticalSizeClass) private var height
    @State private var status = Status()
    @State private var attempt = 0
    @State private var keyboard = 0
    @State private var held = 0
    @AppStorage("muted") private var muted = false
    /// Whether the picture has the bar's place. Then the bar is only shown for a moment.
    @AppStorage("full") private var full = false
    @State private var shown = false
    @State private var stirred = 0
    /// Whether a controller plays there. In another app, it would type.
    @AppStorage private var plays: Bool
    @State private var pad = Pad.here

    init(target: Target) {
        self.target = target
        _plays = AppStorage(wrappedValue: false, "plays \(target.machine.id) \(target.title)")
    }

    /// An upright phone only has room for the buttons and a few words.
    private var narrow: Bool { width == .compact && height == .regular }

    var body: some View {
        VStack(spacing: 0) {
            if !full { bar }
            Screen(json: store.json(target.machine), target: target, status: status, keyboard: keyboard, muted: muted, plays: pad && plays, held: $held) { dismiss() }
                .id(attempt)
                .overlay { if let note = status.note { card(note) } }
        }
        // An iPhone's camera would cover some of it.
        .ignoresSafeArea(.container, edges: full && Style.device == "iPad" ? .all : [])
        .overlay(alignment: .top) { if full { hidden } }
        .background(.black)
        .statusBarHidden()
        .persistentSystemOverlays(.hidden)
        .onChange(of: store.returns) { retry() }
        // One may have come while this opened.
        .onAppear { pad = Pad.here }
        .onReceive(NotificationCenter.default.publisher(for: .GCControllerDidConnect)) { _ in pad = Pad.here }
        .onReceive(NotificationCenter.default.publisher(for: .GCControllerDidDisconnect)) { _ in pad = Pad.here }
    }

    private var bar: some View {
        VStack(spacing: 0) {
            HStack(spacing: narrow ? 6 : 14) {
                Button { dismiss() } label: { Image(systemName: "chevron.left").frame(width: 34, height: 34) }
                    .accessibilityLabel("Close")
                if !narrow || status.news == nil { Text(status.title ?? target.title).font(.subheadline.weight(.medium)).lineLimit(1) }
                if !narrow { Text(target.machine.name).font(.caption).foregroundStyle(.secondary) }
                Spacer()
                if let news = status.news { Text(news).font(.caption).foregroundStyle(Style.warning).lineLimit(narrow ? 2 : 1) }
                if !narrow, let time = status.milliseconds {
                    Text("\(status.way) · \(time, specifier: "%.0f") ms").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
                if !narrow { HStack(spacing: 6) { keys } }
                if pad {
                    Button { plays.toggle() } label: { Image(systemName: plays ? "gamecontroller.fill" : "gamecontroller").frame(width: 34, height: 34) }
                        .accessibilityLabel(plays ? "Controller off" : "Controller on")
                }
                Button { muted.toggle() } label: { Image(systemName: muted ? "speaker.slash" : "speaker.wave.2").frame(width: 34, height: 34) }
                    .accessibilityLabel(muted ? "Sound on" : "Sound off")
                Button { keyboard += 1 } label: { Image(systemName: "keyboard").frame(width: 34, height: 34) }
                    .accessibilityLabel("Keyboard")
                Button { (full, shown) = (!full, false) } label: { Image(systemName: full ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right").frame(width: 34, height: 34) }
                    .accessibilityLabel(full ? "Keep the bar" : "Hide the bar")
            }
            .padding(.horizontal, 12)
            .frame(height: 44)
            .background(Style.background)
            if narrow {
                HStack(spacing: 6) { keys }
                    // Also without any, so the picture keeps its size.
                    .frame(height: 30)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 7)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .background(Style.background)
            }
        }
    }
    /// Over the picture, whose size stays, so the window over there does, too.
    @ViewBuilder private var hidden: some View {
        if shown || status.news != nil {
            bar
                .contentShape(.rect)
                .simultaneousGesture(TapGesture().onEnded { stirred += 1 })
                .task(id: [stirred, held]) {
                    try? await Task.sleep(for: .seconds(4))
                    // What the bar holds still waits for its key.
                    if !Task.isCancelled, held == 0 { shown = false }
                }
        } else {
            Button { shown = true } label: {
                Capsule().fill(.white.opacity(0.4)).stroke(.black.opacity(0.4)).frame(width: 44, height: 5).frame(width: 88, height: 20).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Show the bar")
        }
    }

    @ViewBuilder private var keys: some View {
        // The keys that the keyboard on the screen lacks. These apply to the next one.
        ForEach(status.holding, id: \.flag) { name, flag in
            Button(name) { held ^= flag }
                .font(name.count == 1 ? .body : .subheadline)
                .padding(.horizontal, name.count == 1 ? 0 : 8)
                .frame(minWidth: 34)
                // Around all of it, or a full bar makes it narrower than its name.
                .fixedSize()
                .frame(height: 30)
                .background(held & flag != 0 ? Style.accent.opacity(0.35) : Style.card, in: .rect(cornerRadius: 7))
        }
        ForEach(status.closing) { shortcut in
            Button(shortcut.name) { status.press(shortcut) }
                .font(.subheadline)
                .fixedSize()
                .padding(.horizontal, 8)
                .frame(height: 30)
                .background(Style.card, in: .rect(cornerRadius: 7))
        }
    }

    private func card(_ note: String) -> some View {
        VStack(spacing: 14) {
            if !status.failed { ProgressView() }
            Text(note).multilineTextAlignment(.center)
            if status.failed {
                HStack {
                    Button("Close") { dismiss() }.buttonStyle(.bordered)
                    Button("Try again") { retry() }.buttonStyle(.borderedProminent)
                }
            }
        }
        .padding(24)
        .frame(maxWidth: 420)
        .background(Style.card, in: .rect(cornerRadius: 16))
    }
    private func retry() {
        let title = status.title
        status = Status()
        status.title = title
        attempt += 1
    }
}

private struct Screen: UIViewRepresentable {
    let json: String
    let target: Target
    let status: Status
    let keyboard: Int
    let muted: Bool
    let plays: Bool
    @Binding var held: Int
    let leave: () -> Void

    func makeUIView(context: Context) -> PortalView {
        let view = PortalView(status: status, target: target)
        view.muted = muted
        view.leave = leave
        view.open(json, target.request)
        view.shownKeyboard = keyboard
        return view
    }
    func updateUIView(_ view: PortalView, context: Context) {
        view.held = held
        view.plays = plays
        if view.muted != muted { view.muted = muted }
        view.release = { held = 0 }
        if view.shownKeyboard != keyboard {
            view.shownKeyboard = keyboard
            view.toggleKeyboard()
        }
    }
    static func dismantleUIView(_ view: PortalView, coordinator: ()) { view.close() }
}

/// The picture, and everything that fingers, a pointer and keys do to it.
final class PortalView: UIView, UIGestureRecognizerDelegate, UIPointerInteractionDelegate {
    var held = 0 { didSet { typist.held = held } }
    var release: () -> Void = {}
    /// Ends this, but not what is open there.
    var leave: () -> Void = {}
    var shownKeyboard = 0
    /// Whether a controller's buttons go there.
    var plays = false {
        didSet {
            pad.on = plays
            typist.playing = plays
            // Nobody touches the screen then.
            UIApplication.shared.isIdleTimerDisabled = plays
        }
    }
    /// Then the host doesn't even send any.
    var muted = false { didSet { if size != .zero { mute() } } }

    private let status: Status
    private let follows: Bool
    private let computer: UUID
    /// Everything there, and not just an app.
    private let whole: Bool
    private let session = Session()
    private let decoder = Decoder()
    private let sound = Sound()
    private let video = AVSampleBufferDisplayLayer()
    private let arrow = CALayer()
    private let typist = Typist()
    private let pad = Pad()
    /// Keeps a controller from pressing what is on the screen here, such as the bar.
    private let buttons = GCEventInteraction()
    /// Those of the picture that is on the screen.
    private var size = CGSize.zero
    private var geometry: UInt64 = 0
    private var hot = CGPoint.zero
    private var allowed = false
    /// The last size that the host was asked for, and the next one.
    private var asked = ""
    private var resizing: DispatchWorkItem?
    /// The button of a pointer that is down.
    private var button: Int?
    private var remainder = CGPoint.zero
    private var clicks = (count: 0, time: 0.0, place: CGPoint.zero)

    /// What the host can do.
    private var able: Set<Substring> = []
    /// The last change there that it told of, and the one here that it may ask for.
    private var heard: UInt32 = 0
    private var offered: UInt32?
    /// Commands that wait until a paste has been read.
    private var queue: [(String, UInt64)]?

    init(status: Status, target: Target) {
        self.status = status
        follows = target.follows
        computer = target.machine.id
        whole = target.request.hasPrefix("main") || target.request.hasPrefix("virtual")
        super.init(frame: .zero)
        backgroundColor = .black
        clipsToBounds = true
        isMultipleTouchEnabled = true
        video.videoGravity = .resizeAspect
        layer.addSublayer(video)
        arrow.isHidden = true
        layer.addSublayer(arrow)
        addSubview(typist)
        typist.send = { [weak self] in self?.type($0) }
        pad.send = { [weak self] in self?.send("K \($0) \($1 ? 1 : 0) 0 0") }
        buttons.handledEventTypes = .gamepad
        status.press = { [weak self] in self?.press($0) }
        gestures()
    }
    required init?(coder: NSCoder) { fatalError() }
    override func willMove(toWindow new: UIWindow?) {
        super.willMove(toWindow: new)
        window?.removeInteraction(buttons)
        new?.addInteraction(buttons)
    }

    // MARK: The stream

    func open(_ json: String, _ request: String) {
        session.connected = { [weak self] _, allowed, way in
            DispatchQueue.main.async {
                self?.allowed = allowed
                self?.status.way = way == "quic" ? "QUIC" : "SSH"
                if !allowed { self?.status.note = "This computer doesn't let others control it." }
            }
        }
        session.format = { [decoder] in decoder.learn($0) }
        session.frame = { [weak self, decoder] data, geometry in
            guard let picture = decoder.decode(data) else { return }
            DispatchQueue.main.async { self?.show(picture, geometry) }
        }
        session.audio = { [sound] in sound.play($0) }
        session.cursor = { [weak self] data in DispatchQueue.main.async { self?.shape(data) } }
        session.able = { [weak self] words in DispatchQueue.main.async { self?.able = words } }
        session.copied = { [weak self] packet, change in
            DispatchQueue.main.async {
                guard let self else { return }
                Clipboard.shared.take(packet, from: self.computer)
                self.heard = max(self.heard, change)
            }
        }
        session.kept = { [weak self] why, change in DispatchQueue.main.async { self?.kept(why, change) } }
        session.wanted = { [weak self] change in DispatchQueue.main.async { self?.give(change) } }
        session.refused = { [weak self] in DispatchQueue.main.async { self?.status.tell("It couldn't be pasted there") } }
        session.titled = { [weak self] title in
            DispatchQueue.main.async {
                guard let self, !self.whole, !title.isEmpty else { return }
                self.status.title = title
            }
        }
        session.pulse = { [weak self] time in DispatchQueue.main.async { self?.status.milliseconds = Double(time) / 1000 } }
        session.ended = { [weak self] why in
            guard let self else { return }
            status.failed = true
            (status.holding, status.closing) = ([], [])
            status.milliseconds = nil
            status.note = why.isEmpty ? "It was closed there." : why
        }
        session.open(json, request)
    }
    func close() {
        plays = false
        _ = typist.resignFirstResponder()
        resizing?.cancel()
        session.ended = { _ in }
        session.close()
        sound.end()
    }
    private func mute() { send("U \(muted ? 1 : 0)") }

    private func show(_ picture: CVPixelBuffer, _ geometry: UInt64) {
        var format: CMVideoFormatDescription?
        CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: picture, formatDescriptionOut: &format)
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()), decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        guard let format else { return }
        CMSampleBufferCreateReadyWithImageBuffer(
            allocator: nil, imageBuffer: picture, formatDescription: format, sampleTiming: &timing, sampleBufferOut: &sample)
        guard let sample else { return }
        let marks = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true) as? [NSMutableDictionary]
        marks?.first?[kCMSampleAttachmentKey_DisplayImmediately] = true
        let renderer = video.sampleBufferRenderer
        if renderer.status == .failed { renderer.flush() }
        renderer.enqueue(sample)
        let first = size == .zero
        size = CVImageBufferGetDisplaySize(picture)
        self.geometry = geometry
        if first {
            status.note = nil
            if allowed { (status.holding, status.closing) = (Keys.holding(able), Keys.closing(able)) }
            // The keyboard on the screen would cover the picture.
            if GCKeyboard.coalesced != nil { typist.becomeFirstResponder() }
            send("F")
            if muted { mute() }
            fit()
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        video.frame = bounds
        CATransaction.commit()
        fit()
    }

    /// Asks for a picture as large as this view, once that stays the same for a moment.
    /// It has as many pixels for a point, so text is as large as in other apps here.
    private func fit() {
        guard follows, allowed, size != .zero, bounds.width > 0, bounds.height > 0 else { return }
        resizing?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self, let command = Self.resize(bounds.size, scale: traitCollection.displayScale), command != asked else { return }
            asked = command
            send(command)
        }
        resizing = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: work)
    }
    /// Within what the protocol allows, as Size::fit does it.
    static func pixels(_ size: CGSize, scale: CGFloat) -> (width: Int, height: Int, scale: Int)? {
        let (w, h) = (size.width * scale, size.height * scale)
        guard w > 0, h > 0 else { return nil }
        let factor = min(max(1, 640 / w, 400 / h), 4096 / max(w, h))
        let even = { (v: CGFloat) in Int((v * factor).rounded()) & ~1 }
        guard even(w) >= 640, even(h) >= 400 else { return nil }
        return (even(w), even(h), Int((120 * scale * factor).rounded()))
    }
    static func resize(_ size: CGSize, scale: CGFloat) -> String? {
        pixels(size, scale: scale).map { "S \($0.width) \($0.height) \($0.scale)" }
    }

    private func send(_ command: String) {
        if queue != nil { queue?.append((command, geometry)) } else { session.send(command, at: geometry) }
    }

    // MARK: The clipboard

    private func kept(_ why: UInt8, _ change: UInt32) {
        // As KEPT_NOTHING and KEPT_TOO_LARGE say.
        if why == 3 { Clipboard.shared.emptied(computer) } else { Clipboard.shared.passed(computer) }
        if why == 1 { status.tell("Copied over there only, as it is larger than 64 MB") }
        heard = max(heard, change)
    }
    /// Before something that may paste. The content only leaves when an app asks for it.
    private func offer() {
        guard allowed, able.contains("offer"), let kind = Clipboard.shared.offers(computer) else { return }
        let change = Clipboard.shared.change
        offered = change
        send("O \(kind) \(change) \(heard)")
    }
    /// Once for each offer, and only what was offered.
    private func give(_ change: UInt32) {
        guard offered == change, Clipboard.shared.change == change else { return session.give(change, nil) }
        offered = nil
        Clipboard.shared.read(pasting: false) { [session] in session.give(change, $0) }
    }
    private func paste() {
        guard allowed else { return }
        guard Clipboard.shared.offers(computer) != nil else {
            return Keys.press(Keys.v, Keys.command).forEach(send)
        }
        if whole, able.contains("linux") {
            // Such a desktop has its own idea of Super+V. What it pastes is read now, while
            // iPadOS knows that the user wants that.
            Clipboard.shared.read(pasting: true) { _ in }
            offer()
            return Keys.press(Keys.v, Keys.command).forEach(send)
        }
        guard queue == nil else { return }
        // What is held would get in the way of the key that pastes.
        send("R 0 0 0 0")
        let geometry = geometry
        queue = []
        Clipboard.shared.read(pasting: true) { [weak self] packet in
            guard let self else { return }
            if let packet { session.paste(packet, at: geometry) } else { status.tell("There was nothing to paste") }
            let later = queue ?? []
            queue = nil
            later.forEach { self.session.send($0, at: $1) }
        }
    }

    /// 0…65535 in the picture, or nothing outside of it.
    private func place(_ point: CGPoint, clamped: Bool = false) -> (Int, Int)? {
        guard size != .zero else { return nil }
        let area = AVMakeRect(aspectRatio: size, insideRect: bounds)
        guard clamped || area.contains(point) else { return nil }
        let part = { (v: CGFloat) in Int((min(max(v, 0), 1) * 65535).rounded()) }
        return (part((point.x - area.minX) / area.width), part((point.y - area.minY) / area.height))
    }
    @discardableResult
    private func move(_ point: CGPoint, clamped: Bool = false, flags: Int = 0) -> Bool {
        guard let (x, y) = place(point, clamped: clamped) else { return false }
        send("M \(x) \(y) 0 \(flags)")
        return true
    }

    // MARK: Fingers

    private func gestures() {
        let direct = [UITouch.TouchType.direct.rawValue as NSNumber, UITouch.TouchType.pencil.rawValue as NSNumber]
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped))
        let two = UITapGestureRecognizer(target: self, action: #selector(tappedWithTwo))
        two.numberOfTouchesRequired = 2
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(dragged))
        hold.minimumPressDuration = 0.35
        let pan = UIPanGestureRecognizer(target: self, action: #selector(scrolled))
        for gesture in [tap, two, hold, pan] {
            gesture.allowedTouchTypes = direct
            gesture.delegate = self
            addGestureRecognizer(gesture)
        }
        // A wheel, or two fingers on a touchpad.
        let wheel = UIPanGestureRecognizer(target: self, action: #selector(scrolled))
        wheel.allowedScrollTypesMask = .all
        wheel.allowedTouchTypes = []
        addGestureRecognizer(wheel)
        addGestureRecognizer(UIHoverGestureRecognizer(target: self, action: #selector(hovered)))
        addInteraction(UIPointerInteraction(delegate: self))
    }

    /// Counts quick clicks in the same place, as double and triple clicks.
    private func count(_ point: CGPoint) -> Int {
        let now = CACurrentMediaTime()
        let near = hypot(point.x - clicks.place.x, point.y - clicks.place.y) < 24
        clicks = (near && now - clicks.time < 0.4 ? clicks.count + 1 : 1, now, point)
        return clicks.count
    }
    private func click(_ button: Int, _ point: CGPoint) {
        guard move(point, flags: held) else { return }
        if opensMenus(button, held) { offer() }
        let n = count(point)
        send("B \(button) 1 \(n) \(held)")
        send("B \(button) 0 \(n) \(held)")
        letGo()
    }
    /// Where a click could lead to a menu that pastes.
    private func opensMenus(_ button: Int, _ flags: Int) -> Bool {
        button != 0 || flags & Keys.control != 0 || whole || able.contains("linux")
    }
    private func letGo() { if held != 0 { release() } }

    @objc private func tapped(_ g: UITapGestureRecognizer) { click(0, g.location(in: self)) }
    @objc private func tappedWithTwo(_ g: UITapGestureRecognizer) { click(1, g.location(in: self)) }
    /// Holding a finger down takes hold of something. Without moving, it is a right click.
    private var start: CGPoint?
    @objc private func dragged(_ g: UILongPressGestureRecognizer) {
        let point = g.location(in: self)
        switch g.state {
        case .began:
            start = point
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        case .changed:
            if let from = start {
                guard hypot(point.x - from.x, point.y - from.y) > 8 else { return }
                start = nil
                guard move(from) else { return g.state = .cancelled }
                send("B 0 1 1 0")
            }
            move(point, clamped: true)
        default:
            if let from = start {
                start = nil
                if g.state == .ended { click(1, from) }
            } else {
                move(point, clamped: true)
                send("B 0 0 1 0")
            }
        }
    }
    @objc private func scrolled(_ g: UIPanGestureRecognizer) {
        if g.state == .began {
            remainder = .zero
            move(g.location(in: self))
        }
        let way = g.translation(in: self)
        g.setTranslation(.zero, in: self)
        remainder.x += way.x
        remainder.y += way.y
        let (x, y) = (Int(remainder.x), Int(remainder.y))
        remainder.x -= CGFloat(x)
        remainder.y -= CGFloat(y)
        switch g.state {
        case .began: send("W \(y) \(x) 1 0")
        case .changed: if (x, y) != (0, 0) { send("W \(y) \(x) 2 0") }
        default:
            let speed = g.velocity(in: self)
            send("W \(Int(speed.y)) \(Int(speed.x)) 4 0")
        }
    }

    // MARK: A mouse or touchpad

    @objc private func hovered(_ g: UIHoverGestureRecognizer) {
        let point = g.location(in: self)
        guard g.state == .began || g.state == .changed else { return arrow.isHidden = true }
        follow(point)
        move(point, flags: Keys.flags(g.modifierFlags))
    }
    private func follow(_ point: CGPoint) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        arrow.isHidden = arrow.contents == nil || place(point) == nil
        arrow.frame.origin = CGPoint(x: point.x - hot.x, y: point.y - hot.y)
        CATransaction.commit()
    }
    private func shape(_ data: Data) {
        let bytes = [UInt8](data)
        guard bytes.count > 12 else { return }
        let number = { Int(bytes[$0]) << 8 | Int(bytes[$0 + 1]) }
        let (width, height) = (number(4), number(6))
        guard bytes.count == 12 + 16 * width * height,
              let provider = CGDataProvider(data: Data(bytes[12...]) as CFData) else { return }
        arrow.contents = CGImage(
            width: 2 * width, height: 2 * height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: 8 * width,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        arrow.bounds.size = CGSize(width: width, height: height)
        hot = CGPoint(x: number(8), y: number(10))
        interactions.compactMap { $0 as? UIPointerInteraction }.first?.invalidate()
    }
    func pointerInteraction(_: UIPointerInteraction, styleFor region: UIPointerRegion) -> UIPointerStyle? {
        arrow.contents == nil ? nil : .hidden()
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        guard let touch = touches.first(where: { $0.type == .indirectPointer }), let event else { return }
        let point = touch.location(in: self), flags = Keys.flags(event.modifierFlags)
        guard button == nil, move(point, flags: flags) else { return }
        let pressed = event.buttonMask.contains(.secondary) ? 1 : event.buttonMask.contains(.button(3)) ? 2 : 0
        button = pressed
        if opensMenus(pressed, flags) { offer() }
        send("B \(pressed) 1 \(count(point)) \(flags)")
    }
    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        guard button != nil, let touch = touches.first(where: { $0.type == .indirectPointer }) else { return }
        follow(touch.location(in: self))
        move(touch.location(in: self), clamped: true, flags: Keys.flags(event?.modifierFlags ?? []))
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        guard let pressed = button, let touch = touches.first(where: { $0.type == .indirectPointer }) else { return }
        button = nil
        move(touch.location(in: self), clamped: true)
        send("B \(pressed) 0 \(clicks.count) \(Keys.flags(event?.modifierFlags ?? []))")
    }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { touchesEnded(touches, with: event) }

    // MARK: Keys

    func toggleKeyboard() { typist.toggle() }
    /// What may paste together with V.
    private var pastes: Int { Keys.command | (able.contains("linux") ? Keys.control : 0) }
    /// As the other viewers do it, see docs/shortcuts.md: an app stays open with Command+Q,
    /// and a Mac doesn't hide or leave the only window that is here.
    private func keeps(_ code: Int, _ flags: Int, down: Bool) -> Bool {
        guard !whole, flags & ~Keys.shift == Keys.command else { return false }
        if code == Keys.q, flags == Keys.command {
            if down { leave() }
            return true
        }
        return !able.contains("linux") && !able.contains("windows")
            && [Keys.h, Keys.m, Keys.grave, Keys.tab, Keys.space].contains(code)
    }
    /// Unlike the same keys on a keyboard, see `keeps`, this always gets there.
    private func press(_ shortcut: Keys.Shortcut) {
        Keys.press(shortcut.code, shortcut.flags).forEach(send)
        letGo()
    }
    private func type(_ stroke: Typist.Stroke) {
        switch stroke {
        case .paste: paste()
        case .key(let code, let down, let again, let flags):
            if keeps(code, flags | held, down: down) {
                if !down { letGo() }
                return
            }
            if code == Keys.v, flags == 0, held == Keys.command {
                if down, !again { paste() }
                if !down { letGo() }
                return
            }
            if down, !again, code == Keys.v, (flags | held) & pastes != 0 { offer() }
            send("K \(code) \(down ? 1 : 0) \(again ? 1 : 0) \(flags | held)")
            if !down { letGo() }
        case .text(let text):
            if held != 0, let key = text.lowercased().first.flatMap(Keys.key) {
                if keeps(key.code, held, down: true) {
                    // Not for the other computer.
                } else if key.code == Keys.v, held == Keys.command {
                    paste()
                } else {
                    if key.code == Keys.v, held & pastes != 0 { offer() }
                    Keys.press(key.code, held).forEach(send)
                }
                letGo()
            } else {
                Keys.typing(text).forEach(send)
            }
        case .reset: send("R 0 0 0 0")
        }
    }
}
