import UIKit

/// What waits in the game, one recorded picture after another, while its files come. The pictures are those
/// of the website (`site/assets/game`).
final class Show: UIView {
    /// A picture and what it introduces. The names are those of the game's own texts, or say what kind of thing it is.
    private struct Card {
        let file: String, name: String, line: String
        var tip: String?
        /// The part of the picture that is shown, without the game's own bars at its edges.
        var part = CGRect(x: 0, y: 0, width: 1, height: 1)
        /// Who or what it is about, in that part. It stands clear of the words, whatever shape the screen has.
        var heart = CGPoint(x: 0.5, y: 0.5)
        /// Larger than a wide screen asks for, so that there is room to move it to the right of the words.
        var zoom: CGFloat = 1
        var sparks = false
    }

    private static let cards = [
        Card(file: "scenery", name: "Sanctuary", line: "Lit windows, waterfalls, and somebody who needs your help.",
             tip: "Walk with your left thumb. Drag anywhere else to look around.",
             heart: CGPoint(x: 0.6, y: 0.42)),
        Card(file: "snowhill", name: "Snowhill", line: "Snowhill is waiting. Bring something warm.",
             heart: CGPoint(x: 0.58, y: 0.32)),
        Card(file: "friends", name: "Friends", line: "Visit the world of somebody you know.",
             heart: CGPoint(x: 0.5, y: 0.52), zoom: 1.15),
        Card(file: "home", name: "A home of your own", line: "Every chair and every tree stands where you want it.",
             heart: CGPoint(x: 0.47, y: 0.42), zoom: 1.2),
        Card(file: "pet", name: "Dakota", line: "Winged zebra or striped pegasus? Not even Dakota knows.",
             tip: "Tap the small map at the top right to see the whole one.",
             heart: CGPoint(x: 0.55, y: 0.52), zoom: 1.2),
        Card(file: "race", name: "Kart racing", line: "Three laps, eight karts, one winner.",
             part: CGRect(x: 0.13, y: 0.06, width: 0.74, height: 0.94),
             heart: CGPoint(x: 0.5, y: 0.45), zoom: 1.15),
        Card(file: "fight", name: "Snognosh", line: "He leads the ice trolls, and he wants Snowhill. Stop him.",
             tip: "Tap an enemy, then hold the weapon button.",
             part: CGRect(x: 0.16, y: 0.3, width: 0.72, height: 0.7),
             heart: CGPoint(x: 0.4, y: 0.25)),
        Card(file: "dragon", name: "Dragon", line: "Climb on, if you dare.",
             heart: CGPoint(x: 0.52, y: 0.4), zoom: 1.1, sparks: true),
        Card(file: "phoenix", name: "Phoenix", line: "Made of fire, and it lets you ride.",
             heart: CGPoint(x: 0.53, y: 0.42), zoom: 1.2, sparks: true),
    ]
    private static let gold = UIColor(red: 1, green: 0.82, blue: 0.25, alpha: 1)
    /// (R) Seconds a picture stays, and those of a change.
    private static let stays = 7.5, fades = 1.2

    /// Name, line, tip and dots, for whoever lays the screen out.
    let words = UIStackView()
    private let name = UILabel()
    private let line = UILabel()
    private let tip = UILabel()
    let dots = UIPageControl()

    /// The pictures' part of the screen. A tall one ends in plain colour, where the words are.
    private let stage = UIView()
    private let shade = CAGradientLayer()
    private let dim = UIView()
    private let sparks = CAEmitterLayer()
    private var picture: UIImageView?
    private var at = 0
    /// The next picture, ready to be drawn. No more than this one waits.
    private var ready: (at: Int, image: UIImage)?
    private var asked: Int?
    private var timer: Timer?
    private(set) var plays = false
    private var ended = false

    init(back: UIColor) {
        super.init(frame: .zero)
        backgroundColor = back
        isAccessibilityElement = false
        accessibilityElementsHidden = true
        stage.clipsToBounds = true
        addSubview(stage)
        shade.colors = [0.35, 0, 0, 0.72, 1].map { back.withAlphaComponent($0).cgColor }
        shade.locations = [0, 0.16, 0.38, 0.72, 1]
        stage.layer.addSublayer(shade)
        shade.zPosition = 1
        sparks.zPosition = 2
        sparks.emitterShape = .line
        sparks.birthRate = 0
        sparks.emitterCells = [Self.spark()]
        stage.layer.addSublayer(sparks)
        dim.backgroundColor = back
        dim.alpha = 0.78
        addSubview(dim)

        name.font = Self.big()
        name.textColor = Self.gold
        line.font = .preferredFont(forTextStyle: .title3)
        line.textColor = .white
        tip.font = .preferredFont(forTextStyle: .footnote)
        tip.textColor = UIColor(white: 1, alpha: 0.95)
        for label in [name, line, tip] {
            label.numberOfLines = 0
            label.adjustsFontForContentSizeCategory = true
            label.layer.shadowOpacity = 0.9
            label.layer.shadowRadius = label == name ? 5 : 3
            label.layer.shadowOffset = CGSize(width: 0, height: 1)
            words.addArrangedSubview(label)
        }
        words.axis = .vertical
        words.spacing = 3
        words.isUserInteractionEnabled = false
        // They are a trimming: at the largest sizes the state of the download needs the room.
        words.maximumContentSizeCategory = .accessibilityMedium
        dots.numberOfPages = Self.cards.count
        dots.currentPageIndicatorTintColor = Self.gold
        dots.isUserInteractionEnabled = false
        dots.isAccessibilityElement = false
        show(0)
    }

    required init?(coder: NSCoder) { fatalError("made in code only") }

    deinit { timer?.invalidate() }

    // MARK: What the screen tells it

    /// Play, or stand still and dark behind a question. Nothing moves then, and nothing is loaded.
    func play(_ on: Bool) {
        guard on != plays else { return }
        plays = on
        darken()
        if on { settle() } else { rest() }
    }

    /// Something is wrong and is said in front of the pictures.
    var waits = false { didSet { if waits != oldValue { darken() } } }
    /// Large letters take most of a small screen: the name is enough then, on a darker picture.
    var crowded = false {
        didSet {
            guard crowded != oldValue else { return }
            line.isHidden = crowded
            tip.isHidden = crowded || tip.text == nil
            darken()
        }
    }

    private func darken() {
        UIView.animate(withDuration: 0.4) { self.dim.alpha = !self.plays ? 0.78 : self.waits ? 0.6 : self.crowded ? 0.4 : 0 }
    }

    /// The app went to the background: no timer, no motion.
    func rest() {
        timer?.invalidate()
        timer = nil
        sparks.birthRate = 0
        picture?.layer.removeAllAnimations()
    }

    /// Go on after `rest`.
    func settle() {
        guard plays else { return }
        drift()
        wait()
    }

    func turn(_ by: Int) {
        guard plays, !ended else { return }
        show((at + by + Self.cards.count) % Self.cards.count)
    }

    /// The last picture and this instead of its name.
    func end(_ title: String, _ text: String) {
        ended = true
        show(Self.cards.count - 1)
        timer?.invalidate()
        (name.text, line.text, line.isHidden, tip.isHidden) = (title, text, false, true)
        UIAccessibility.post(notification: .screenChanged, argument: name)
    }

    /// Near the end of the download the brightest one.
    func reveal() {
        if plays, !ended, at != Self.cards.count - 1 { show(Self.cards.count - 1) }
    }

    // MARK: Pictures

    /// Nothing large moves for who does not want it, and none for a hot or nearly empty phone.
    private var calm: Bool {
        let device = ProcessInfo.processInfo
        return UIAccessibility.isReduceMotionEnabled || device.isLowPowerModeEnabled || device.thermalState.rawValue >= 2
    }

    private func show(_ to: Int) {
        at = to
        timer?.invalidate()
        if let ready, ready.at == to {
            self.ready = nil
            put(ready.image)
        } else {
            load(to)
        }
    }

    /// Read and unpack a picture on another thread, for now or for later.
    private func load(_ which: Int) {
        guard asked != which else { return }
        asked = which
        let card = Self.cards[which]
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let file = Bundle.main.url(forResource: card.file, withExtension: "webp")
            var image = file.flatMap { UIImage(contentsOfFile: $0.path) }
            if let whole = image?.cgImage, card.part.width < 1 {
                let (wide, high) = (CGFloat(whole.width), CGFloat(whole.height))
                let part = CGRect(x: card.part.minX * wide, y: card.part.minY * high, width: card.part.width * wide, height: card.part.height * high)
                image = whole.cropping(to: part).map { UIImage(cgImage: $0) }
            }
            let unpacked = image?.preparingForDisplay()
            DispatchQueue.main.async {
                guard let self else { return }
                if self.asked == which { self.asked = nil }
                guard let unpacked else { return }
                if self.at == which, self.dots.currentPage != which || self.picture == nil {
                    self.put(unpacked)
                } else if which == (self.at + 1) % Self.cards.count {
                    self.ready = (which, unpacked)
                }
            }
        }
    }

    private func put(_ image: UIImage) {
        let (old, new, card) = (picture, UIImageView(image: image), Self.cards[at])
        picture = new
        stage.addSubview(new)
        place()
        new.alpha = 0
        let gentle = calm
        UIView.animate(withDuration: old == nil ? 0.5 : Self.fades, delay: 0, options: .curveEaseInOut) {
            new.alpha = 1
        } completion: { _ in old?.removeFromSuperview() }
        dots.currentPage = at
        if !ended {
            (name.text, line.text, tip.text) = (card.name, card.line, card.tip.map { "Tip: " + $0 })
            tip.isHidden = crowded || card.tip == nil
        }
        for (index, label) in [name, line, tip].enumerated() {
            label.layer.removeAllAnimations()
            label.alpha = 0
            label.transform = gentle ? .identity : CGAffineTransform(translationX: 0, y: 14)
            UIView.animate(withDuration: 0.7, delay: 0.35 + 0.3 * Double(index), options: .curveEaseOut) {
                label.alpha = 1
                label.transform = .identity
            }
        }
        guard plays else { return }
        drift()
        if card.sparks, !gentle { glow() }
        wait()
    }

    private func wait() {
        guard !ended else { return }
        load((at + 1) % Self.cards.count)
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: Self.stays, repeats: false) { [weak self] _ in self?.turn(1) }
    }

    /// The system moves the picture by itself, at 30 pictures a second: the app does nothing for it.
    private func drift() {
        guard let picture, !calm else { return }
        let side: CGFloat = at % 2 == 0 ? 1 : -1
        for (key, from, to) in [("transform.scale", 1.05, 1.13), ("transform.translation.x", 0.02 * side * bounds.width, -0.02 * side * bounds.width)] {
            let move = CABasicAnimation(keyPath: key)
            (move.fromValue, move.toValue) = (from, to)
            move.duration = Self.stays + Self.fades
            move.timingFunction = CAMediaTimingFunction(name: .easeOut)
            move.fillMode = .forwards
            move.isRemovedOnCompletion = false
            move.preferredFrameRateRange = CAFrameRateRange(minimum: 15, maximum: 30, preferred: 30)
            picture.layer.add(move, forKey: key)
        }
    }

    /// A few sparks rise, for two seconds.
    private func glow() {
        sparks.birthRate = 1
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self] in self?.sparks.birthRate = 0 }
    }

    private static func spark() -> CAEmitterCell {
        let size = CGSize(width: 12, height: 12)
        let dot = UIGraphicsImageRenderer(size: size).image { context in
            let colors = [UIColor.white, gold, gold.withAlphaComponent(0)].map(\.cgColor) as CFArray
            guard let blend = CGGradient(colorsSpace: nil, colors: colors, locations: [0, 0.45, 1]) else { return }
            let middle = CGPoint(x: 6, y: 6)
            context.cgContext.drawRadialGradient(blend, startCenter: middle, startRadius: 0, endCenter: middle, endRadius: 6, options: [])
        }
        let cell = CAEmitterCell()
        cell.contents = dot.cgImage
        (cell.birthRate, cell.lifetime, cell.lifetimeRange) = (14, 4, 1.5)
        (cell.velocity, cell.velocityRange) = (70, 40)
        (cell.emissionLongitude, cell.emissionRange) = (-.pi / 2, 0.6)
        (cell.scale, cell.scaleRange, cell.alphaSpeed) = (0.4, 0.3, -0.2)
        return cell
    }

    private static func big() -> UIFont {
        let plain = UIFont.systemFont(ofSize: 38, weight: .heavy)
        let round = plain.fontDescriptor.withDesign(.rounded).map { UIFont(descriptor: $0, size: 38) } ?? plain
        return UIFontMetrics(forTextStyle: .largeTitle).scaledFont(for: round)
    }

    // MARK: Where it is

    override func layoutSubviews() {
        super.layoutSubviews()
        let before = stage.bounds.size
        stage.frame = CGRect(x: 0, y: 0, width: bounds.width, height: min(bounds.height, max(bounds.width * 0.7, bounds.height * 0.8)))
        dim.frame = bounds
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        shade.frame = stage.bounds
        sparks.frame = stage.bounds
        sparks.emitterPosition = CGPoint(x: stage.bounds.midX, y: stage.bounds.height * 0.55)
        sparks.emitterSize = CGSize(width: stage.bounds.width * 0.7, height: 1)
        CATransaction.commit()
        if before != stage.bounds.size {
            picture?.layer.removeAllAnimations()
            place()
            if plays { drift() }
        }
    }

    /// Cover the whole of its part of the screen, around what matters in the picture.
    private func place() {
        guard let picture, let size = picture.image?.size, stage.bounds.width > 0 else { return }
        let (room, card) = (stage.bounds.size, Self.cards[at])
        let wide = room.width > room.height * 1.2
        let scale = max(room.width / size.width, room.height / size.height) * (wide ? card.zoom : 1)
        let drawn = CGSize(width: size.width * scale, height: size.height * scale)
        // The heart goes there, as far as the picture reaches.
        let left = min(0, max(room.width - drawn.width, room.width * (wide ? 0.62 : 0.5) - drawn.width * card.heart.x))
        let top = min(0, max(room.height - drawn.height, room.height * (wide ? 0.36 : 0.45) - drawn.height * card.heart.y))
        picture.bounds = CGRect(origin: .zero, size: drawn)
        picture.center = CGPoint(x: left + drawn.width / 2, y: top + drawn.height / 2)
    }
}

/// How far the download is, with a mark for each stage.
final class ProgressBar: UIView {
    /// What is said from this part of the bytes on. Only bytes that are really here count.
    static let stages: [(from: Double, words: String)] = [
        (0.25, "The road to Sacred Grove has begun"), (0.5, "Halfway to Sacred Grove"),
        (0.75, "You can almost see the lights of Sanctuary"), (0.9, "Nearly there. The phoenix is waking"),
    ]

    static func stage(_ done: UInt64, _ total: UInt64) -> Int? {
        stages.lastIndex { total > 0 && Double(done) >= $0.from * Double(total) }
    }

    private let fill = CAGradientLayer()
    private var marks: [CALayer] = []

    var part = 0.0 {
        didSet {
            guard part != oldValue else { return }
            accessibilityValue = part.formatted(.percent.precision(.fractionLength(0)))
            setNeedsLayout()
        }
    }

    init() {
        super.init(frame: .zero)
        isAccessibilityElement = true
        accessibilityLabel = "Download"
        accessibilityTraits = .updatesFrequently
        backgroundColor = UIColor(red: 0.03, green: 0.06, blue: 0.12, alpha: 0.85)
        layer.borderWidth = 1.5
        layer.borderColor = UIColor(red: 0.85, green: 0.62, blue: 0.2, alpha: 1).cgColor
        layer.cornerRadius = 8
        fill.colors = [UIColor(red: 1, green: 0.93, blue: 0.55, alpha: 1), UIColor(red: 1, green: 0.76, blue: 0.2, alpha: 1), UIColor(red: 0.93, green: 0.5, blue: 0.1, alpha: 1)].map(\.cgColor)
        fill.cornerRadius = 5
        layer.addSublayer(fill)
        for _ in Self.stages {
            let mark = CALayer()
            layer.addSublayer(mark)
            marks.append(mark)
        }
        heightAnchor.constraint(equalToConstant: 16).isActive = true
    }

    required init?(coder: NSCoder) { fatalError("made in code only") }

    override func layoutSubviews() {
        super.layoutSubviews()
        let room = bounds.insetBy(dx: 3, dy: 3)
        fill.isHidden = part <= 0
        fill.frame = CGRect(x: room.minX, y: room.minY, width: max(room.height, room.width * min(part, 1)), height: room.height)
        for (mark, stage) in zip(marks, Self.stages) {
            mark.frame = CGRect(x: room.minX + room.width * stage.from - 1, y: room.minY, width: 2, height: room.height)
            mark.backgroundColor = UIColor(white: part >= stage.from ? 0 : 1, alpha: 0.35).cgColor
        }
    }

    /// A stage was reached.
    func shine() {
        layer.shadowColor = UIColor(red: 1, green: 0.8, blue: 0.3, alpha: 1).cgColor
        layer.shadowRadius = 10
        layer.shadowOffset = .zero
        let glow = CABasicAnimation(keyPath: "shadowOpacity")
        (glow.fromValue, glow.toValue, glow.duration) = (1, 0, 2.5)
        layer.add(glow, forKey: "glow")
    }
}
