import Network
import UIKit

/// The game's files that the app downloads itself: private to the app and left out of backups,
/// because they can be downloaded again.
final class Download {
    fileprivate let fetch: OpaquePointer
    /// Holds the downloads and is itself no game folder.
    let root: URL

    init?() {
        var folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("game", isDirectory: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try folder.setResourceValues(values)
        } catch { return nil }
        guard let fetch = fr_fetch_new(folder.path) else { return nil }
        self.fetch = fetch
        root = folder
    }

    deinit { fr_fetch_end(fetch) }

    /// What this version of the app plays with, once it is all there.
    var current: URL? { folder(older: false) }
    /// Only an earlier version's files are here. The server in this app is newer than they are, so it
    /// must not open the player's world with them, unless `olderPlays` says so.
    var outdated: Bool { current == nil && folder(older: true) != nil }
    /// Whether they do for playing all the same, because only the patch number of their release differs.
    fileprivate var olderPlays: Bool { fr_fetch_older_plays(fetch) }
    fileprivate var status: FRFetchStatus { fr_fetch_status(fetch) }

    /// What the player's own folder lacks, in a sentence, unless the player has said to play without it.
    func lacks(_ own: URL) -> String? {
        let lacks = fr_fetch_lacks(fetch, own.path).map { String(cString: $0) }
        return lacks == UserDefaults.standard.string(forKey: Self.withoutKey) ? nil : lacks
    }

    /// Whether the player's own folder lacks something and is of another release: then it is left alone.
    func foreign(_ own: URL) -> Bool { fr_fetch_foreign(fetch, own.path) }

    private static let withoutKey = "playWithout"

    fileprivate func playWithout(_ lacks: String) { UserDefaults.standard.set(lacks, forKey: Self.withoutKey) }

    /// Remove what the current files have replaced. Nothing may be reading it any more.
    func tidy() { fr_fetch_tidy(fetch) }

    /// Give up on the update for now: the older files, whole again, or nil if they are not for playing.
    fileprivate func goBack() -> URL? {
        fr_fetch_go_back(fetch).map { URL(fileURLWithPath: String(cString: $0), isDirectory: true) }
    }

    private func folder(older: Bool) -> URL? {
        fr_fetch_folder(fetch, older).map { URL(fileURLWithPath: String(cString: $0), isDirectory: true) }
    }
}

/// Says how big the download is, asks before mobile data, and shows how it goes, before pictures of the game.
final class DownloadController: UIViewController {
    /// `done` is about the app's own files, `filled` and `without` about the player's.
    enum Choice { case done, folder, filled, without, older(URL) }

    /// Whether the download was running, so that it goes on after the app was ended.
    private static let runningKey = "downloading"

    private let download: Download
    private let choice: (Choice) -> Void
    private let update: Bool
    /// The update can wait: the older files do as well.
    private let patch: Bool
    /// The player does not want the update now.
    private var later = false
    private let repair: Bool
    /// What the player's own folder lacks. Then only that is downloaded, into it.
    private let lacks: String?
    /// The player's own folder is of another release. It is left alone, and the app's own files are offered.
    private let foreign: Bool
    /// Those are here already.
    private let ready: Bool
    private var note: String?
    /// The files are all there, and yet the game does not open.
    private var broken: Bool
    private var mobileData = false
    private var network: NWPath?
    private let monitor = NWPathMonitor()
    private var timer: Timer?
    private var background = UIBackgroundTaskIdentifier.invalid
    private var speed = Speed()

    /// The stage that the download was in when this looked last. It is told only when a later one is reached.
    private var stage: Int?
    /// Something was downloaded here, so its end is worth a word.
    private var fetched = false
    /// Everything is here, and the player has not gone in yet.
    private var finished = false

    private let back = UIColor(red: 0.05, green: 0.09, blue: 0.16, alpha: 1)
    private lazy var pictures = Show(back: back)
    private let heading = UILabel()
    private let detail = UILabel()
    private let bar = ProgressBar()
    private let reached = UILabel()
    private let amount = UILabel()
    /// `detail`, small, while the pictures play.
    private let hint = UILabel()
    private let column = UIStackView()
    private let foot = UIStackView()
    /// Below the pictures, or in the middle as a question.
    private var low: [NSLayoutConstraint] = []
    private var middle: [NSLayoutConstraint] = []
    /// The first button in the colours of the game, but not while it would only stop what goes on.
    private var gold: Bool? {
        didSet {
            guard let gold, gold != oldValue else { return }
            main.configuration?.baseBackgroundColor = gold ? UIColor(red: 1, green: 0.78, blue: 0.24, alpha: 1) : .systemGray5
            main.configuration?.baseForegroundColor = gold ? back : .label
        }
    }
    private let main = UIButton(configuration: .filled())
    private let second = UIButton(configuration: .gray())

    /// With `repair` it checks all files at once and brings the damaged ones again. `own` is a folder of the
    /// player's that lacks something.
    init(_ download: Download, note: String?, repair: Bool = false, own: URL? = nil, choice: @escaping (Choice) -> Void) {
        self.download = download
        self.repair = repair
        self.note = note
        self.choice = choice
        foreign = own.map(download.foreign) ?? false
        ready = foreign && download.current != nil
        lacks = foreign ? nil : own.flatMap(download.lacks)
        broken = lacks == nil && !foreign && download.current != nil
        update = lacks == nil && !foreign && download.outdated
        patch = update && download.olderPlays
        fr_fetch_bring(download.fetch, lacks == nil ? nil : own?.path)
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .fullScreen
    }

    required init?(coder: NSCoder) { fatalError("made in code only") }

    override var supportedInterfaceOrientations: UIInterfaceOrientationMask { .landscape }
    override var prefersStatusBarHidden: Bool { true }

    override func viewDidLoad() {
        super.viewDidLoad()
        overrideUserInterfaceStyle = .dark
        view.backgroundColor = back
        pictures.frame = view.bounds
        pictures.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(pictures)
        heading.font = .preferredFont(forTextStyle: .title1)
        detail.font = .preferredFont(forTextStyle: .body)
        detail.textColor = .secondaryLabel
        amount.font = UIFontMetrics(forTextStyle: .callout).scaledFont(for: .monospacedDigitSystemFont(ofSize: 16, weight: .regular))
        reached.font = .preferredFont(forTextStyle: .headline)
        hint.font = .preferredFont(forTextStyle: .footnote)
        hint.textColor = UIColor(white: 1, alpha: 0.85)
        for label in [heading, detail, reached, amount, hint] {
            label.numberOfLines = 0
            label.adjustsFontForContentSizeCategory = true
        }
        main.addAction(UIAction { [weak self] _ in self?.press() }, for: .touchUpInside)
        second.addAction(UIAction { [weak self] _ in self?.pressSecond() }, for: .touchUpInside)
        let buttons = UIStackView(arrangedSubviews: [second, main])
        buttons.spacing = 12
        buttons.distribution = .fillEqually
        pictures.dots.setContentHuggingPriority(.required, for: .horizontal)
        pictures.dots.setContentCompressionResistancePriority(.required, for: .horizontal)
        let line = UIStackView(arrangedSubviews: [reached, pictures.dots])
        line.alignment = .center
        let counts = UIStackView(arrangedSubviews: [amount, hint])
        counts.axis = .vertical
        counts.spacing = 2
        foot.addArrangedSubview(counts)
        foot.addArrangedSubview(buttons)
        for part in [pictures.words, heading, detail, line, bar, foot] { column.addArrangedSubview(part) }
        column.axis = .vertical
        column.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(column)
        let safe = view.safeAreaLayoutGuide
        middle = [
            column.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            column.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            column.wide(540),
            column.widthAnchor.constraint(lessThanOrEqualTo: safe.widthAnchor, constant: -32),
        ]
        low = [
            column.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 20),
            column.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -20),
            column.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -12),
        ]
        for (side, by) in [(UISwipeGestureRecognizer.Direction.left, 1), (.right, -1)] {
            let swipe = Swipe(target: self, action: #selector(turn))
            (swipe.direction, swipe.by) = (side, by)
            view.addGestureRecognizer(swipe)
        }
        view.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        monitor.pathUpdateHandler = { [weak self] path in self?.network = path }
        monitor.start(queue: .main)
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(hidden), name: UIApplication.didEnterBackgroundNotification, object: nil)
        center.addObserver(self, selector: #selector(shown), name: UIApplication.willEnterForegroundNotification, object: nil)
        // An update that only moves files over has nothing to ask.
        let free = update && download.status.total == 0
        if repair || !broken && (free || UserDefaults.standard.bool(forKey: Self.runningKey)) { start() }
        show()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in self?.show() }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        arrange()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        pictures.play(false)
        timer?.invalidate()
        monitor.cancel()
        UIApplication.shared.isIdleTimerDisabled = false
    }

    // MARK: What the player does

    private var running: Bool {
        ![FRFetchIdle, FRFetchReady, FRFetchFailed].contains(download.status.phase)
    }

    @objc private func turn(_ swipe: Swipe) { pictures.turn(swipe.by) }
    @objc private func tapped() { pictures.turn(1) }

    private func press() {
        if finished {
            leave(lacks == nil ? .done : .filled)
        } else if ready {
            leave(.done)
        } else if running {
            UserDefaults.standard.set(false, forKey: Self.runningKey)
            fr_fetch_pause(download.fetch)
        } else if !mobileData, network?.isExpensive == true || network?.isConstrained == true {
            ask()
        } else {
            start()
        }
    }

    private func pressSecond() {
        let status = download.status
        if status.phase == FRFetchWaiting, status.problem == FRFetchNotAllowed { return ask() }
        // The files so far stay for another time.
        fr_fetch_pause(download.fetch)
        UserDefaults.standard.set(false, forKey: Self.runningKey)
        if let lacks {
            download.playWithout(lacks)
            leave(.without)
        } else if patch, !later, let older = download.goBack() {
            leave(.older(older))
        } else if update, !later {
            later = true
            show()
        } else {
            leave(.folder)
        }
    }

    private func ask() {
        let size = Self.bytes(download.status.total - min(download.status.done, download.status.total))
        let alert = UIAlertController(
            title: "Use mobile data?",
            message: "There is no Wi-Fi, or it is a hotspot or in Low Data Mode. Up to \(size) are left to download, which may cost you money.",
            preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Wait for Wi-Fi", style: .cancel) { [weak self] _ in self?.start() })
        alert.addAction(UIAlertAction(title: "Use mobile data", style: .default) { [weak self] _ in
            self?.mobileData = true
            self?.start()
        })
        present(alert, animated: true)
    }

    private func start() {
        UserDefaults.standard.set(true, forKey: Self.runningKey)
        let problem = download.status.problem
        fr_fetch_start(download.fetch, mobileData, broken || problem == FRFetchDisk)
        (broken, note, later) = (false, nil, false)
        speed = Speed()
        show()
    }

    private func leave(_ choice: Choice) {
        timer?.invalidate()
        timer = nil
        // From below, so that a question on top of this screen goes too.
        presentingViewController?.dismiss(animated: true) { [choice, tell = self.choice] in tell(choice) }
    }

    /// The game goes away. What was fetched stays, and the download goes on the next time.
    func end() {
        timer?.invalidate()
        timer = nil
        monitor.cancel()
        fr_fetch_pause(download.fetch)
        UIApplication.shared.isIdleTimerDisabled = false
        endBackground()
    }

    // MARK: Leaving the screen

    /// The system gives some seconds more, which finish what is on its way. Then the download stops
    /// cleanly, before the app is frozen in the middle of it.
    @objc private func hidden() {
        pictures.rest()
        guard running else { return }
        background = UIApplication.shared.beginBackgroundTask { [weak self] in
            guard let self else { return }
            fr_fetch_pause(download.fetch)
            endBackground()
        }
    }

    @objc private func shown() {
        endBackground()
        pictures.settle()
        if UserDefaults.standard.bool(forKey: Self.runningKey), !running { start() }
    }

    private func endBackground() {
        guard background != .invalid else { return }
        UIApplication.shared.endBackgroundTask(background)
        background = .invalid
    }

    // MARK: What it shows

    /// The pictures play while something goes on. A question or an error has the screen for itself.
    private func arrange() {
        let play = running || finished
        gold = finished || !running
        let large = traitCollection.preferredContentSizeCategory.isAccessibilityCategory
        let small = large || view.bounds.width < 600
        pictures.crowded = large && view.bounds.height < 500
        let across: NSLayoutConstraint.Axis = play && !small ? .horizontal : .vertical
        if foot.axis != across || foot.spacing == 0 {
            foot.axis = across
            foot.alignment = across == .horizontal ? .center : .fill
            foot.spacing = across == .horizontal ? 20 : play ? 8 : 16
        }
        guard play == middle[0].isActive || !middle[0].isActive && !low[0].isActive else { return }
        NSLayoutConstraint.deactivate(play ? middle : low)
        NSLayoutConstraint.activate(play ? low : middle)
        column.spacing = play ? 8 : 16
        foot.spacing = across == .horizontal ? 20 : play ? 8 : 16
        for label in [heading, detail, amount] { label.textAlignment = play ? .natural : .center }
        pictures.play(play)
    }

    /// All is here: say so once, over the last picture, and go in at a press.
    private func finish() {
        finished = true
        UIApplication.shared.isIdleTimerDisabled = false
        endBackground()
        bar.part = 1
        bar.isHidden = false
        for part in [heading, detail, reached, pictures.dots, amount, hint, second] { part.isHidden = true }
        pictures.words.isHidden = false
        pictures.end("Your world is ready", "Everything is here. Come in.")
        set(main, "Enter")
        arrange()
    }

    private func show() {
        if finished { return }
        let status = download.status
        if status.phase == FRFetchReady, !broken, !ready {
            UserDefaults.standard.set(false, forKey: Self.runningKey)
            if timer != nil { if fetched { finish() } else { leave(lacks == nil ? .done : .filled) } }
            return
        }
        if !running {
            endBackground()
            // The app may have been frozen before the pause at its end took hold.
            let wanted = UserDefaults.standard.bool(forKey: Self.runningKey)
            if status.phase == FRFetchIdle, wanted, timer != nil, UIApplication.shared.applicationState == .active {
                return start()
            }
        }
        // Without a connection there is nothing to stay awake for.
        let away = [FRFetchOffline, FRFetchNotAllowed].contains(status.problem)
        UIApplication.shared.isIdleTimerDisabled = running && !away
        let (done, total) = (Self.bytes(status.done), Self.bytes(status.total))
        let counted = status.total > 0 && (running || status.done > 0)
        let device = UIDevice.current.model
        bar.isHidden = !counted
        bar.part = status.total > 0 ? Double(status.done) / Double(status.total) : 0
        amount.isHidden = !counted
        amount.text = "\(done) of \(total)"
        var button = status.done > 0 ? "Continue" : "Download"
        let own = "I have the files"
        var other = lacks != nil ? "Play without them" : update && !later ? patch ? "Not now" : "Later" : own
        switch status.phase {
        case FRFetchListing, FRFetchComparing, FRFetchChecking:
            heading.text = status.phase == FRFetchListing ? "Asking what is needed" : "Checking the files"
            detail.text = "This does not use your connection much."
            amount.text! += " checked"
            button = "Pause"
        case FRFetchDownloading:
            heading.text = "Downloading"
            detail.text = "Keep the app open. If you leave it, it goes on where it was when you come back."
            speed.take(status.done)
            if let left = speed.left(status.total - min(status.done, status.total)) { amount.text! += "  ·  \(left)" }
            button = "Pause"
        case FRFetchWaiting:
            speed = Speed()
            heading.text = "Waiting"
            detail.text = Self.waiting(status.problem)
            if status.problem == FRFetchNotAllowed { other = "Use mobile data" }
            button = "Pause"
        case FRFetchFailed:
            heading.text = "The download stopped"
            detail.text = Self.failed(status, device)
            button = status.problem == FRFetchDisk ? "Check and try again" : "Try again"
        default:
            let (disk, room) = (Self.bytes(status.disk), Self.bytes(status.need))
            if broken {
                heading.text = "The game's files do not open"
                detail.text = "The app can check them and download the damaged ones again. Your character is safe."
                button = "Check the files"
            } else if later {
                heading.text = "Your world waits"
                detail.text = "This version of the app needs newer game files. Your world could be damaged with the old ones, so it does not start before the new ones are here. Your character stays as it is."
            } else if let lacks, status.done == 0 {
                heading.text = "Some files are missing"
                detail.text = "Your copy of the game is not whole. \(lacks) The app can download just that: \(total), with \(room) free on this \(device). Without it, things in the game stay empty or invisible."
            } else if foreign {
                heading.text = "Another version of the game"
                detail.text = "Your copy of the game is not the version that this app plays, or some of its files are damaged. It stays as it is. "
                if ready {
                    detail.text! += "The app has files of its own and can go on with them."
                    button = "Use the app's files"
                } else {
                    detail.text! += "The app can download files of its own: \(total), over Wi-Fi. They take \(disk) on this \(device), which needs \(room) free."
                }
            } else if status.done > 0 {
                heading.text = "Paused"
                detail.text = "What is there stays there."
            } else if update {
                heading.text = "New game files"
                detail.text = "This version of the app has newer files: up to \(total) to download, with \(room) free on this \(device). Your character stays as it is."
                if patch { detail.text! += " You can also play with the older files and do this another time." }
            } else {
                heading.text = "The game's files"
                detail.text = "Free Realms needs the files of the original game, which are not part of this app. It can download them from the community's server: \(total), over Wi-Fi. They take \(disk) on this \(device), which needs \(room) free."
            }
        }
        if let note, !running { detail.text = note + "\n\n" + (detail.text ?? "") }
        tell(status)
        set(main, button)
        set(second, other)
        // Nothing for most players: only before the download, and when it has failed.
        second.isHidden = other == own && (running || status.phase == FRFetchIdle && status.done > 0 && !broken && !foreign)
        arrange()
    }

    /// What the pictures leave room for: waiting is said in full, the rest in small.
    private func tell(_ status: FRFetchStatus) {
        let waits = status.phase == FRFetchWaiting
        let plays = running && !waits
        pictures.waits = waits
        detail.textColor = waits ? .label : .secondaryLabel
        (heading.isHidden, detail.isHidden) = (plays, plays)
        pictures.words.isHidden = !plays
        pictures.dots.isHidden = !plays
        (reached.isHidden, hint.isHidden) = (!plays, !plays)
        guard plays else { return }
        hint.text = detail.text
        guard status.phase == FRFetchDownloading else { return reached.text = heading.text }
        fetched = true
        let now = ProgressBar.stage(status.done, status.total)
        reached.text = now.map { ProgressBar.stages[$0].words } ?? "Your adventure is on its way"
        if let now, let before = stage, now > before {
            bar.shine()
            UIAccessibility.post(notification: .announcement, argument: reached.text)
            if now == ProgressBar.stages.count - 1 { pictures.reveal() }
        }
        stage = now ?? -1
    }

    private func set(_ button: UIButton, _ title: String) {
        if button.configuration?.title != title { button.configuration?.title = title }
    }

    private static func waiting(_ problem: FRFetchProblem) -> String {
        switch problem {
        case FRFetchOffline: return "There is no connection. The download goes on by itself when it is back."
        case FRFetchNotAllowed: return "There is no Wi-Fi. The download goes on by itself when it is back."
        default: return "The server does not answer. The app keeps trying for a while."
        }
    }

    private static func failed(_ status: FRFetchStatus, _ device: String) -> String {
        switch status.problem {
        case FRFetchNoSpace:
            let room = status.need > 0 ? "\(bytes(status.need)) more" : "more space"
            return "This \(device) is too full. The game needs \(room). Delete something, then try again."
        case FRFetchDamaged:
            return "The server sent a damaged file several times. Nothing damaged was kept. Try again later."
        case FRFetchRelease:
            return "The list of files is not signed by this project, or not made for this app. Nothing was changed. Try again later, or update the app."
        case FRFetchDisk:
            return "This \(device) could not store or read a file. Restarting it may help."
        default:
            return "The server does not answer, or no longer has the files. What is there stays there. Try again later."
        }
    }

    private static func bytes(_ count: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(clamping: count), countStyle: .file)
    }
}

/// How fast it was over the last seconds, and so how long it still takes.
private struct Speed {
    private var seen: [(at: CFTimeInterval, bytes: UInt64)] = []

    mutating func take(_ bytes: UInt64) {
        let now = CACurrentMediaTime()
        seen.append((now, bytes))
        seen.removeAll { now - $0.at > 15 }
    }

    func left(_ bytes: UInt64) -> String? {
        guard let first = seen.first, let last = seen.last, last.at - first.at > 4, last.bytes > first.bytes else { return nil }
        let minutes = Double(bytes) / (Double(last.bytes - first.bytes) / (last.at - first.at)) / 60
        return minutes < 1 ? "less than a minute left" : "about \(Int(minutes.rounded(.up))) min left"
    }
}

/// A swipe that knows which picture it leads to.
private final class Swipe: UISwipeGestureRecognizer { var by = 0 }

extension UIView {
    /// This wide, or as wide as a narrow window lets it be.
    func wide(_ width: CGFloat) -> NSLayoutConstraint {
        let wide = widthAnchor.constraint(equalToConstant: width)
        wide.priority = .defaultHigh
        return wide
    }
}
