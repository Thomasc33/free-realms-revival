import UIKit

/// What `fr_transfer_status` says (`app/src/transfer.rs`).
private struct TransferStatus: Decodable {
    enum Phase: String, Decodable {
        case idle, connecting, comparing, ask, askPeople, copying, waiting, done, worlds, failed
    }
    enum Way: String, Decodable { case nothing, same, send, receive, choose, restored, kept }
    struct Earlier: Decodable {
        let name: String, characters: [String], device: String, kept: Double, size: Int64
    }

    let phase: Phase, way: Way
    let pc: String, mine: [String], theirs: [String], older: Bool, update: Bool, warning: String, people: [String], anew: Bool
    let worlds: [Earlier], saved: Double, played: [Double?], dated: Bool, lost: Bool, full: Bool, why: String, unreached: Bool
}

/// The first screen of a player without a world, and later the way to move their world to and from
/// their PC and to go back to an earlier one. The solo server is stopped for as long as it shows.
final class WorldController: UIViewController {
    private static let network =
        "Check that both are on the same Wi-Fi, and that Free Realms may use the local network in Settings."

    private weak var game: GameController?
    /// There is no world yet, so there is nothing to go back to.
    private let first: Bool
    private let done: () -> Void
    private var task: OpaquePointer?
    private var shown: TransferStatus.Phase?
    /// Waits for the game to be saved and stopped, and then for a task.
    private var timer: Timer?
    private var scanner: ScannerView?
    private var background = UIBackgroundTaskIdentifier.invalid
    private var limit: Timer?
    private let device = UIDevice.current.model

    private let heading = UILabel()
    private let detail = UILabel()
    private let extra = UIStackView()
    private let buttons = UIStackView()
    private let column = UIStackView()
    private let whole = UIStackView()

    init(_ game: GameController, first: Bool, done: @escaping () -> Void) {
        self.game = game
        self.first = first
        self.done = done
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .fullScreen
    }

    required init?(coder: NSCoder) { fatalError("made in code only") }

    deinit { fr_transfer_end(task) }

    override var supportedInterfaceOrientations: UIInterfaceOrientationMask { .landscape }
    override var prefersStatusBarHidden: Bool { true }

    override func viewDidLoad() {
        super.viewDidLoad()
        overrideUserInterfaceStyle = .dark
        view.backgroundColor = UIColor(red: 0.05, green: 0.09, blue: 0.16, alpha: 1)
        heading.font = .preferredFont(forTextStyle: .title1)
        detail.font = .preferredFont(forTextStyle: .body)
        detail.textColor = .secondaryLabel
        for label in [heading, detail] {
            label.numberOfLines = 0
            label.textAlignment = .center
            label.adjustsFontForContentSizeCategory = true
        }
        buttons.spacing = 12
        buttons.distribution = .fillEqually
        extra.axis = .vertical
        extra.spacing = 12
        column.axis = .vertical
        column.spacing = 16
        [heading, detail, extra, buttons].forEach(column.addArrangedSubview)
        whole.spacing = 24
        whole.alignment = .center
        whole.addArrangedSubview(column)
        whole.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(whole)
        let safe = view.safeAreaLayoutGuide
        let middle = whole.centerYAnchor.constraint(equalTo: safe.centerYAnchor)
        middle.priority = .defaultHigh
        NSLayoutConstraint.activate([
            whole.centerXAnchor.constraint(equalTo: safe.centerXAnchor),
            middle,
            whole.heightAnchor.constraint(lessThanOrEqualTo: safe.heightAnchor, constant: -16),
            // Out of the way of the keyboard.
            whole.bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor, constant: -8),
            column.widthAnchor.constraint(lessThanOrEqualToConstant: 560),
            column.widthAnchor.constraint(greaterThanOrEqualToConstant: 280),
            whole.widthAnchor.constraint(lessThanOrEqualTo: safe.widthAnchor, constant: -32),
        ])
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(hidden), name: UIApplication.didEnterBackgroundNotification, object: nil)
        center.addObserver(self, selector: #selector(returned), name: UIApplication.willEnterForegroundNotification, object: nil)
        if first { menu() } else { hold() }
    }

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        // In a narrow window everything stands below each other.
        for stack in [whole, buttons] { stack.axis = view.bounds.width < 640 ? .vertical : .horizontal }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        timer?.invalidate()
        scanner?.stop()
        UIApplication.shared.isIdleTimerDisabled = false
    }

    // MARK: The screens

    /// Everything on the screen, replaced at once.
    private func show(_ title: String, _ text: String, _ views: [UIView], side: UIView? = nil, _ actions: [UIButton]) {
        scanner?.stop()
        scanner = nil
        heading.text = title
        detail.text = text
        detail.isHidden = text.isEmpty
        for stack in [extra, buttons] { stack.arrangedSubviews.forEach { $0.removeFromSuperview() } }
        whole.arrangedSubviews.filter { $0 !== column }.forEach { $0.removeFromSuperview() }
        views.forEach(extra.addArrangedSubview)
        extra.isHidden = views.isEmpty
        actions.forEach(buttons.addArrangedSubview)
        buttons.isHidden = actions.isEmpty
        // A task changes the screen by itself, too. The second tap of a double tap on the last screen must
        // not press what is now in the same place, least of all agree to what nobody has read yet.
        actions.forEach { $0.isEnabled = false }
        DispatchQueue.main.asyncAfter(deadline: .now() + (task == nil ? 0.4 : 1)) { actions.forEach { $0.isEnabled = true } }
        if let side { whole.addArrangedSubview(side) }
        UIAccessibility.post(notification: .screenChanged, argument: heading)
    }

    private func show(_ title: String, _ text: String, _ actions: [UIButton]) { show(title, text, [], actions) }

    private func button(_ title: String, main: Bool = false, _ act: @escaping (WorldController) -> Void) -> UIButton {
        var look = main ? UIButton.Configuration.filled() : .gray()
        // For a title of two lines.
        look.titleTextAttributesTransformer = .init { attributes in
            let middle = NSMutableParagraphStyle()
            middle.alignment = .center
            return attributes.merging(.init([.paragraphStyle: middle]))
        }
        return UIButton(configuration: look, primaryAction: UIAction(title: title) { [weak self] _ in
            if let self { act(self) }
        })
    }

    private func busy() -> UIView {
        let wheel = UIActivityIndicatorView(style: .large)
        wheel.startAnimating()
        return wheel
    }

    /// Stop the solo server, which saves, before anything touches the world.
    private func hold() {
        show("Saving your world", "", [busy()], [])
        fr_world_hold(game?.client)
        watch { me in
            switch fr_world(me.game?.client) {
            case 2: return
            case 4:
                me.timer?.invalidate()
                me.show("Your world could not be saved", "Go back to the game and try again. Nothing was moved.", [
                    me.button("Back to the game", main: true) { $0.leave() }
                ])
            default:
                me.timer?.invalidate()
                me.menu()
            }
        }
    }

    private func watch(_ look: @escaping (WorldController) -> Void) {
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in if let self { look(self) } }
    }

    /// Whether the launcher that players have can show the code for this app. Turn it on once a launcher with
    /// `PHONE_APP_IS_OUT` (`launcher/src/moving.rs`) is released. Until then the first screens do not offer
    /// what nobody could finish; "Your world" in the game's menu still does.
    private static let launcherShowsCode = false

    /// The way in from a PC, on the screens of a first start.
    private func fromPC(main: Bool = false) -> [UIButton] {
        Self.launcherShowsCode ? [button("Continue from my PC", main: main) { $0.scan() }] : []
    }

    private func menu() {
        end()
        // The world of a backup comes before a new one, and once it is here this is no first start any more.
        let standing = first ? fr_world_standing(game?.client) : 2
        if standing == 1 { return run(fr_transfer_backup(game?.client, device)) }
        let earlier = button("Earlier worlds") { $0.earlier() }
        if standing == 0 {
            let new = button("New world", main: true) { $0.new() }
            let kept = game?.hasEarlierWorlds == true ? [earlier] : []
            show("Free Realms", "Play alone in a world of your own. It is saved on this \(device) and in its backups.", [new] + fromPC(main: true) + kept)
        } else {
            let check = game?.canCheckFiles == true ? [button("Check the files") { $0.game?.checkFiles() }] : []
            if !first, fr_world_broken(game?.client) {
                let backup = button("Continue the backup's") { $0.run(fr_transfer_backup($0.game?.client, $0.device)) }
                let pc = button("Continue from my PC") { $0.scan() }
                return show("Your character did not get in", "If trying again does not help, the backup has your world as it was before. You can also go on with an earlier world or your PC's.",
                            [button("Try again", main: true) { $0.leave() }, backup, earlier, pc])
            }
            let pc = button("Continue from my PC", main: true) { $0.scan() }
            show("Your world", "Continue on the device you like. Whichever has the newer progress brings it to the other.",
                 [button("Back to the game") { $0.leave() }] + check + [earlier, pc])
        }
    }

    private func new() {
        fr_world_new(game?.client)
        dismiss(animated: true, completion: done)
    }

    private func leave() {
        end()
        dismiss(animated: true) { [game, done] in
            if let client = game?.client { _ = fr_open(client, nil) }
            done()
        }
    }

    private func scan() {
        end()
        let type = button("Enter the code") { $0.enter() }
        let back = button("Back") { $0.menu() }
        let camera = ScannerView { [weak self] code in self?.join(code) } other: { [weak self] in
            self?.detail.text = "That is not a Free Realms code. On your PC, open the launcher and choose Continue on your phone."
        }
        camera.widthAnchor.constraint(equalToConstant: 280).isActive = true
        camera.heightAnchor.constraint(equalToConstant: 280).isActive = true
        show("Continue from my PC",
             "On your PC, open the launcher and choose Continue on your phone. Then point your \(device) at the code.",
             [], side: camera, [back, type])
        scanner = camera
        camera.look { [weak self, weak camera] trouble in
            guard let self, let camera, scanner === camera else { return }
            camera.removeFromSuperview()
            scanner = nil
            if trouble == .refused {
                detail.text = "Free Realms may not use the camera. Allow it in Settings, or enter the code."
                buttons.addArrangedSubview(button("Settings") { _ in
                    if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
                })
            } else {
                detail.text = "The camera cannot be used. Enter the code that your PC shows."
            }
        }
    }

    private func enter() {
        let field = UITextField()
        field.borderStyle = .roundedRect
        field.placeholder = "FRW1/…"
        field.accessibilityLabel = "Code"
        field.autocapitalizationType = .allCharacters
        field.keyboardType = .asciiCapable
        field.autocorrectionType = .no
        field.spellCheckingType = .no
        field.smartDashesType = .no
        field.smartQuotesType = .no
        field.clearButtonMode = .whileEditing
        field.returnKeyType = .go
        field.addAction(UIAction { [weak self, weak field] _ in self?.join(field?.text ?? "") }, for: .primaryActionTriggered)
        show("Enter the code", "Copy it from your PC. It works once, for 3 minutes. Don't share it.", [field], [
            button("Back") { $0.scan() },
            button("Continue", main: true) { [weak field] me in me.join(field?.text ?? "") },
        ])
        field.becomeFirstResponder()
    }

    // MARK: A task

    private func join(_ code: String) {
        view.endEditing(true)
        run(fr_transfer_join(game?.client, device, code))
    }

    private func earlier(_ name: String? = nil, restore: Bool = false) {
        run(fr_transfer_earlier(game?.client, device, name, restore))
    }

    private func run(_ task: OpaquePointer?) {
        end()
        guard let task else {
            return show("That did not work", "The game's files are missing.", [button("Back", main: true) { $0.menu() }])
        }
        self.task = task
        UIApplication.shared.isIdleTimerDisabled = true
        watch { $0.look() }
        look()
    }

    /// Ends a task that runs, cleanly.
    func end() {
        timer?.invalidate()
        fr_transfer_end(task)
        (task, shown) = (nil, nil)
        UIApplication.shared.isIdleTimerDisabled = false
        endBackground()
    }

    private func status() -> TransferStatus? {
        guard let task, let json = fr_transfer_status(task) else { return nil }
        return try? JSONDecoder().decode(TransferStatus.self, from: Data(bytes: json, count: strlen(json)))
    }

    private func look() {
        guard let status = status(), status.phase != shown else { return }
        shown = status.phase
        let cancel = button("Cancel") { $0.cancel() }
        switch status.phase {
        case .idle, .connecting: show("Looking for your PC", "", [busy()], [cancel])
        case .comparing: show(!status.pc.isEmpty ? "Connected to \(status.pc)" : status.way == .kept ? "Your world" : "Earlier worlds", "", [busy()], [cancel])
        case .ask: ask(status)
        case .askPeople:
            // Not where the button was that led here.
            show(status.anew ? "Before you continue" : "Who can do what there", status.warning, status.people.isEmpty ? [] : [text(status.people)], [
                button("Use it") { fr_transfer_answer($0.task, 3) }, cancel,
            ])
        case .copying: show("Copying your world", "Keep the app open.", [busy()], [cancel])
        case .waiting:
            show("Look at your PC", status.way == .receive
                 ? "Your \(device) has the world. Your PC asks once more, so that it knows."
                 : "Your PC asks whether to use this world.", [busy()], [button("Stop waiting") { $0.cancel() }])
        case .worlds: list(status.worlds)
        case .done, .failed: finish(status)
        }
    }

    /// Lines that scroll when there is no room for all. A label could not hold thousands.
    private func text(_ lines: [String]) -> UIView {
        let text = UITextView()
        text.text = lines.joined(separator: "\n")
        text.font = .preferredFont(forTextStyle: .callout)
        text.adjustsFontForContentSizeCategory = true
        text.textAlignment = .center
        text.backgroundColor = .clear
        (text.isEditable, text.isSelectable) = (false, false)
        text.indicatorStyle = .white
        let line = text.font?.lineHeight ?? 20
        // A long one is cut off by the screen, not by this.
        let height = text.heightAnchor.constraint(equalToConstant: min(CGFloat(lines.count) * 2, 40) * line + 16)
        height.priority = .defaultLow
        NSLayoutConstraint.activate([
            height,
            text.heightAnchor.constraint(greaterThanOrEqualToConstant: 2 * line),
            text.wide(540),
        ])
        DispatchQueue.main.async { [weak text] in text?.flashScrollIndicators() }
        return text
    }

    private func ask(_ status: TransferStatus) {
        let mine = status.mine.joined(separator: "\n"), theirs = status.theirs.joined(separator: "\n")
        let yes = { (me: WorldController) in fr_transfer_answer(me.task, 0) }
        let sealed = Date(timeIntervalSince1970: status.saved).formatted(date: .abbreviated, time: .shortened)
        let lost = status.lost ? "\nThe backup's newest copy cannot be read. This is the one before it." : ""
        switch status.way {
        case .kept where status.mine.isEmpty:
            let broken = status.older ? "\nThe one that was on this \(device) cannot be read. It is kept under Earlier worlds." : ""
            // With another world here, that one is settled first.
            let pc = !first ? [button("Back") { $0.menu() }] : status.older ? [] : fromPC()
            show("Your world from the backup", "\(theirs)\nAs it was on \(sealed). What you played after that is not in it.\(lost)\(broken)",
                 pc + [button("Continue", main: true, yes)])
        case .kept:
            let (here, there) = (status.played[0], status.played[1])
            let sides = UIStackView(arrangedSubviews: [
                side("On this \(device)", mine + "\n" + played(here, newer: status.dated && there.map { $0 < here ?? 0 } == true)),
                side("In the backup", theirs + "\n" + played(there, newer: status.dated && here.map { $0 < there ?? 0 } == true)),
            ])
            sides.distribution = .fillEqually
            sides.spacing = 24
            show("There are two worlds. Which one do you want to continue?",
                 "They can't be combined. The other one is kept, and you can go back to it." + lost, [sides], [
                     button("Continue the \(device)'s") { fr_transfer_answer($0.task, 1) },
                     button("Continue the backup's") { fr_transfer_answer($0.task, 2) },
                 ])
        case .send:
            show("Send to my PC", "Your \(device) has newer progress.\n\(mine)", [
                button("Cancel") { $0.cancel() }, button("Send to my PC", main: true, yes),
            ])
        case .choose where status.mine.isEmpty:
            show("The world on this \(device) cannot be read", "\(status.why)\nYour PC has this one:\n\(theirs)\nIf you continue it here, the other is kept under Earlier worlds.\(newer(status))", [
                button("Cancel") { $0.cancel() },
                button("Continue the PC's", main: true) { fr_transfer_answer($0.task, 2) },
            ])
        case .choose:
            let sides = UIStackView(arrangedSubviews: [
                side("On this \(device)", mine + "\n" + played(status.played[0])),
                // Its own word, so it is no reason to call one the newer.
                side("On \(status.pc)", theirs + "\n" + played(status.played[1])),
            ])
            sides.distribution = .fillEqually
            sides.spacing = 24
            show("You played on both. Which one do you want to continue?",
                 "The two can't be combined. The other one is kept, and you can go back to it." + newer(status), [sides], [
                     button("Continue the \(device)'s") { fr_transfer_answer($0.task, 1) },
                     button("Continue the PC's") { fr_transfer_answer($0.task, 2) },
                     button("Not now") { $0.cancel() },
                 ])
        default:
            let older = status.older ? "\nThe copy on this \(device) is older. It is kept under Earlier worlds." : ""
            show("Continue this world?", "\(theirs)\nFrom \(status.pc).\(older)\(newer(status))", [
                button("Cancel") { $0.cancel() }, button("Continue", main: true, yes),
            ])
        }
    }

    private func played(_ at: Double?, newer: Bool = false) -> String {
        let when = at.map { Date(timeIntervalSince1970: $0).formatted(date: .abbreviated, time: .shortened) } ?? "unknown"
        return "Last played: \(when)" + (newer ? "\nThis one is newer." : "")
    }

    private func newer(_ status: TransferStatus) -> String {
        status.update ? "\nYour PC has an older version of the game. Once you have played here, update it before you go back." : ""
    }

    private func side(_ title: String, _ text: String) -> UIView {
        let (top, below) = (UILabel(), UILabel())
        top.font = .preferredFont(forTextStyle: .headline)
        below.font = .preferredFont(forTextStyle: .callout)
        (top.text, below.text) = (title, text)
        for label in [top, below] {
            label.textAlignment = .center
            label.numberOfLines = 0
        }
        let stack = UIStackView(arrangedSubviews: [top, below])
        stack.axis = .vertical
        stack.alignment = .fill
        stack.spacing = 4
        // Equal heights leave the lines at the top.
        let filler = UIView()
        filler.setContentHuggingPriority(.fittingSizeLevel, for: .vertical)
        stack.addArrangedSubview(filler)
        return stack
    }

    private func finish(_ status: TransferStatus) {
        timer?.invalidate()
        UIApplication.shared.isIdleTimerDisabled = false
        endBackground()
        let play = button("Play", main: true) { $0.leave() }
        if status.phase == .failed {
            if status.full {
                return show("There is no room for the other world", status.why, [
                    button("Back") { $0.menu() }, button("Earlier worlds", main: true) { $0.earlier() },
                ])
            }
            if status.way == .kept, first {
                let new = button("New world") { me in
                    me.confirm("Begin a new world?", "The one from the backup does not come back by itself.", "New world", .default) { $0.new() }
                }
                return show("The world from the backup did not open", status.why + " Whatever you choose, it is kept. Once this app can read it, it is under Earlier worlds.",
                            [new] + fromPC() + [button("Try again", main: true) { $0.menu() }])
            }
            let hint = status.unreached ? "\n" + Self.network : ""
            return show("That did not work", status.why + hint, [
                button("Back", main: true) { $0.menu() }
            ])
        }
        let untold = status.why.isEmpty ? "" : "\nYour PC does not know yet. Tell it with a new code the next time you change."
        switch status.way {
        case .send: show("Sent to \(status.pc)", "Your PC now has this world. You can go on there.", [button("Back to the game", main: true) { $0.leave() }])
        case .receive: show("Your world is here", "Go on where you were on \(status.pc)." + untold, [play])
        case .kept where !status.why.isEmpty:
            show("Your world on this \(device) goes on", "The one in the backup cannot be used now. \(status.why) It is kept. Once this app can read it, it is under Earlier worlds.", [play])
        case .kept: leave()
        case .restored: show("Your earlier world is back", "The one you had is kept under Earlier worlds.", [play])
        case .nothing: show("There is no world yet", "Neither your PC nor this \(device) has one.", [button("Back", main: true) { $0.menu() }])
        case .same, .choose: show("Up to date", "Your PC and your \(device) are up to date.", [button("Back to the game", main: true) { $0.leave() }])
        }
    }

    private func cancel() {
        guard let status = status() else { return }
        guard fr_transfer_cancel(task) else {
            detail.isHidden = false
            detail.text = "It is too late to cancel: your world is just being put in place. That takes a moment."
            return
        }
        // The PC's world was chosen and is here already.
        if status.phase == .waiting, status.way == .receive {
            timer?.invalidate()
            untold()
        } else {
            menu()
        }
    }

    private func untold() {
        show("Your world is here", "Your PC does not know yet. Tell it with a new code the next time you change.", [
            button("Play", main: true) { $0.leave() }
        ])
    }

    // MARK: Earlier worlds

    private func list(_ worlds: [TransferStatus.Earlier]) {
        let back = button("Back", main: true) { $0.menu() }
        if worlds.isEmpty { return show("Earlier worlds", "There are none yet. A world that another one replaces is kept here.", [back]) }
        let rows = UIStackView(arrangedSubviews: worlds.map(row))
        rows.axis = .vertical
        rows.spacing = 16
        rows.translatesAutoresizingMaskIntoConstraints = false
        let scroll = UIScrollView()
        scroll.addSubview(rows)
        let height = scroll.heightAnchor.constraint(equalTo: rows.heightAnchor)
        height.priority = .defaultLow
        show("Earlier worlds", first ? "" : "Your present world is kept here too.", [scroll], [back])
        NSLayoutConstraint.activate([
            rows.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            rows.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            rows.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            rows.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            rows.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor),
            scroll.wide(540),
            height,
        ])
    }

    private func row(_ world: TransferStatus.Earlier) -> UIView {
        let label = UILabel()
        label.numberOfLines = 0
        label.font = .preferredFont(forTextStyle: .callout)
        let date = Date(timeIntervalSince1970: world.kept).formatted(date: .abbreviated, time: .shortened)
        let size = ByteCountFormatter.string(fromByteCount: world.size, countStyle: .file)
        let what = world.characters.isEmpty ? "A world that cannot be read" : world.characters.joined(separator: "\n")
        label.text = "\(what)\n\(date), \(world.device.isEmpty ? size : world.device)"
        let restore = button("Go back to this") { me in
            me.confirm("Go back to this world?", "Your present world is kept under Earlier worlds.", "Go back to it", .default) {
                $0.earlier(world.name, restore: true)
            }
        }
        let delete = button("Delete") { me in
            me.confirm("Delete this world?", "It cannot be brought back.", "Delete", .destructive) { $0.earlier(world.name) }
        }
        for button in [restore, delete] {
            button.setContentHuggingPriority(.required, for: .horizontal)
            button.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        let row = UIStackView(arrangedSubviews: [label, restore, delete])
        row.alignment = .center
        row.spacing = 12
        return row
    }

    private func confirm(_ title: String, _ text: String, _ yes: String, _ style: UIAlertAction.Style, _ act: @escaping (WorldController) -> Void) {
        let alert = UIAlertController(title: title, message: text, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: yes, style: style) { [weak self] _ in if let self { act(self) } })
        present(alert, animated: true)
    }

    // MARK: Leaving the app

    /// The system gives about half a minute more, and ends an app that does not stop in time. So the
    /// transfer stops well before; a world that is just being moved in is finished or undone at the
    /// next start.
    @objc private func hidden() {
        guard task != nil, let phase = shown, ![.worlds, .done, .failed].contains(phase) else { return }
        background = UIApplication.shared.beginBackgroundTask { [weak self] in self?.stopAway() }
        let limit = Timer(timeInterval: 15, repeats: false) { [weak self] _ in self?.stopAway() }
        RunLoop.main.add(limit, forMode: .common)
        self.limit = limit
    }

    private func stopAway() {
        guard background != .invalid else { return }
        let status = status()
        let running = status.map { ![.done, .failed].contains($0.phase) } == true
        let stopped = running && fr_transfer_cancel(task)
        // The PC still hears of it.
        Thread.sleep(forTimeInterval: 0.2)
        endBackground()
        guard stopped, let status else { return }
        timer?.invalidate()
        if status.phase == .waiting, status.way == .receive { return untold() }
        show("The transfer stopped", "The app was closed for too long. Nothing was changed on this \(device). Show a new code on your PC and try again.", [
            button("Back", main: true) { $0.menu() }
        ])
    }

    @objc private func returned() { endBackground() }

    private func endBackground() {
        limit?.invalidate()
        guard background != .invalid else { return }
        UIApplication.shared.endBackgroundTask(background)
        background = .invalid
    }
}

extension GameController {
    /// Before the first start there is no world, and the player says which one they want. Later the
    /// game's menu leads to the same screen.
    func askForWorld() {
        if fr_world(client) == 1 { showWorld(first: true) }
        if fr_world_wanted(client) { showWorld(first: false) }
    }

    func showWorld(first: Bool) {
        guard let client, fr_ready(client) || fr_world(client) == 4, presentedViewController == nil else { return }
        pause()
        present(WorldController(self, first: first) { [weak self] in self?.resume() }, animated: !first)
    }

    var hasEarlierWorlds: Bool {
        let kept = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("backup/earlier", isDirectory: true)
        return (try? FileManager.default.contentsOfDirectory(atPath: kept.path).isEmpty) == false
    }
}

extension URL {
    /// Make this folder and leave it out of the device's backups: it changes while one is made, and holds
    /// this device's private key. The backup gets one sealed copy of the world instead (`app/src/backup.rs`).
    func keptOutOfBackups() -> URL {
        var (folder, values) = (self, URLResourceValues())
        values.isExcludedFromBackup = true
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try folder.setResourceValues(values)
        } catch { NSLog("the world's folder may be in backups: %@", error.localizedDescription) }
        return self
    }
}

/// Words that only this device knows: a backup does not carry them, nor does a new phone get them from the
/// old one. So a world that came along is told from one that was played here.
enum DeviceMark {
    /// Nil when the keychain gives no answer.
    static func read() -> String? {
        let item: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword, kSecAttrService: "device-mark", kSecAttrAccount: "world",
            kSecAttrSynchronizable: false,
        ]
        var found: CFTypeRef?
        let looked = SecItemCopyMatching(item.merging([kSecReturnData: true]) { $1 } as CFDictionary, &found)
        if looked == errSecSuccess { return (found as? Data).flatMap { String(data: $0, encoding: .utf8) }.flatMap(here) }
        guard looked == errSecItemNotFound else {
            NSLog("the keychain gives no answer: %d", looked)
            return nil
        }
        let mark = UUID().uuidString
        let made = SecItemAdd(item.merging([
            kSecValueData: Data(mark.utf8), kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]) { $1 } as CFDictionary, nil)
        if made != errSecSuccess { NSLog("the keychain keeps nothing: %d", made) }
        return made == errSecSuccess ? here(mark) : nil
    }

    /// With the system's own number for this device: people report that such an item came along when a phone
    /// was moved directly to a new one. Nil as long as the system does not tell it.
    private static func here(_ mark: String) -> String? {
        UIDevice.current.identifierForVendor.map { "\(mark) \($0.uuidString)" }
    }
}
