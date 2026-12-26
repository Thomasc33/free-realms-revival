import CoreMotion
import MediaAccessibility
import UIKit
import UniformTypeIdentifiers

/// The view the Rust client draws on.
final class GameView: UIView {
    override class var layerClass: AnyClass { CAMetalLayer.self }
}

/// Feeds the client its size, its frames and the player's fingers, and finds the game files:
/// the app's own folder (Files, or Finder over a cable) or any other the player picks.
final class GameController: UIViewController, UIDocumentPickerDelegate, UITextFieldDelegate {
    private static let folderKey = "gameFolder"

    private(set) var client: OpaquePointer?
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0
    private var folder: URL?
    /// The player's own folder, while it lacks something and nobody has said to play without that.
    private var lacking: URL?
    private lazy var download = Download()
    private let motion = CMMotionManager()
    private var failed = false
    /// The downloaded files are being put right, so nothing opens them.
    private var checking = false
    /// The time the system gives to finish a save in the background.
    private var saving = UIBackgroundTaskIdentifier.invalid
    private let choose = UIButton(configuration: .filled())
    private let check = UIButton(configuration: .filled())
    private let world = UIButton(configuration: .filled())
    private let line = UITextField()
    /// What is written in it now, as the game says it: a name, a number, a sentence.
    private var entry: UInt32?
    /// The game's own letters, once its files are there.
    private var letters: CGFont?

    override func loadView() { view = GameView() }
    override var supportedInterfaceOrientations: UIInterfaceOrientationMask { .landscape }
    override var prefersStatusBarHidden: Bool { true }
    // A swipe up near the stick must not leave the game at once.
    override var preferredScreenEdgesDeferringSystemGestures: UIRectEdge { .all }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.isMultipleTouchEnabled = true
        view.backgroundColor = .black
        choose.setTitle("Choose the game folder", for: .normal)
        choose.addAction(UIAction { [weak self] _ in self?.pick() }, for: .touchUpInside)
        check.addAction(UIAction { [weak self] _ in self?.checkFiles() }, for: .touchUpInside)
        world.setTitle("Your world", for: .normal)
        world.addAction(UIAction { [weak self] _ in self?.showWorld(first: false) }, for: .touchUpInside)
        (choose.isHidden, check.isHidden, world.isHidden) = (true, true, true)
        let ways = UIStackView(arrangedSubviews: [world, check, choose])
        ways.spacing = 12
        ways.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(ways)
        NSLayoutConstraint.activate([
            ways.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            ways.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -24),
        ])
        line.isHidden = true
        // The game draws the box; this is only the text and the caret in it.
        line.borderStyle = .none
        line.textColor = .white
        line.tintColor = UIColor(red: 1, green: 0.85, blue: 0.35, alpha: 1)
        line.keyboardAppearance = .dark
        line.adjustsFontSizeToFitWidth = true
        // No bar with buttons at the bottom when an iPad has a real keyboard.
        line.inputAssistantItem.leadingBarButtonGroups = []
        line.inputAssistantItem.trailingBarButtonGroups = []
        // Names take ' and -, not the curly and the long ones.
        line.smartQuotesType = .no
        line.smartDashesType = .no
        line.delegate = self
        line.addTarget(self, action: #selector(edited), for: .editingChanged)
        view.addSubview(line)
        let link = CADisplayLink(target: self, selector: #selector(frame))
        link.isPaused = true
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        layout()
    }

    override func viewSafeAreaInsetsDidChange() {
        super.viewSafeAreaInsetsDidChange()
        layout()
    }

    private func layout() {
        guard let window = view.window, view.bounds.width > 0, view.bounds.height > 0 else { return }
        let scale = window.screen.scale
        view.contentScaleFactor = scale
        let (width, height) = (UInt32(view.bounds.width * scale), UInt32(view.bounds.height * scale))
        if client == nil {
            // Without a link the game has been stopped.
            if failed || link == nil { return }
            let layer = Unmanaged.passUnretained(view.layer).toOpaque()
            let save = saveFolder().path
            leaveOutGameFiles()
            fr_arrive(save, DeviceMark.read(), UIDevice.current.model)
            client = fr_start(layer, whole(gameFolder()).path, save, width, height)
            if client == nil { return fail() }
            if motion.isDeviceMotionAvailable { fr_can_tilt(client) }
            tellCalm()
            showRescue()
            // The app may have ended before the last update was tidied up.
            if folder == nil, fr_ready(client) { download?.tidy() }
            offerDownload()
        }
        let safe = view.safeAreaInsets
        fr_resize(client, width, height, Float(scale), Float(safe.left), Float(safe.top), Float(safe.right), Float(safe.bottom))
    }

    private func fail() {
        failed = true
        let label = UILabel(frame: view.bounds)
        label.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        label.text = "This device cannot draw the game."
        label.numberOfLines = 0
        if let problem = fr_problem() { label.text! += "\n\n" + String(cString: problem) }
        label.textColor = .white
        label.textAlignment = .center
        view.addSubview(label)
    }

    // MARK: Frames

    func pause() {
        link?.isPaused = true
        motion.stopDeviceMotionUpdates()
        if let client { fr_release(client) }
    }

    func leave() {
        guard let client else { return }
        fr_leave(client)
        guard saving == .invalid else { return }
        saving = UIApplication.shared.beginBackgroundTask(withName: "save") { [weak self] in self?.endSaving() }
        waitForSave()
    }

    private func waitForSave() {
        guard saving != .invalid else { return }
        guard let client, fr_saving(client) else { return endSaving() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.waitForSave() }
    }

    private func endSaving() {
        guard saving != .invalid else { return }
        UIApplication.shared.endBackgroundTask(saving)
        saving = .invalid
    }

    /// The end of this controller's game. The link holds the controller, so it has to go too.
    func stop() {
        link?.invalidate()
        link = nil
        motion.stopDeviceMotionUpdates()
        (presentedViewController as? DownloadController)?.end()
        (presentedViewController as? WorldController)?.end()
        download = nil
        if let client { fr_stop(client) }
        client = nil
        endSaving()
        folder?.stopAccessingSecurityScopedResource()
        folder = nil
    }

    override func didReceiveMemoryWarning() {
        super.didReceiveMemoryWarning()
        if let client { fr_low_memory(client) }
    }

    /// The game files that the player copied in: 5 GB that would leave a backup no room for the world.
    private func leaveOutGameFiles() {
        let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        for name in ["client", "server"] {
            let folder = documents.appendingPathComponent(name, isDirectory: true)
            if FileManager.default.fileExists(atPath: folder.path) { _ = folder.keptOutOfBackups() }
        }
    }

    /// Effects flash less when the phone is set to less motion or dimmed flashing lights.
    private func tellCalm() {
        var calm = UIAccessibility.isReduceMotionEnabled
        if #available(iOS 17, *) { calm = calm || MADimFlashingLightsEnabled() }
        if let client { fr_calm(client, calm) }
    }

    func resume() {
        leaveOutGameFiles()
        tellCalm()
        // The files may have been copied in meanwhile. Never under a screen that moves the world or
        // puts the files right.
        if let client, !fr_ready(client), !checking, presentedViewController == nil { open(client, nil) }
        last = 0
        link?.isPaused = presentedViewController is DownloadController || presentedViewController is WorldController
    }

    @objc private func frame(_ link: CADisplayLink) {
        let dt = last == 0 ? link.duration : link.timestamp - last
        last = link.timestamp
        guard let client else { return }
        tilt(client)
        fr_frame(client, Float(dt))
        showRescue()
        askForWorld()
        write(client)
    }

    /// Tell the game how the device is held, while it asks for that. This needs no permission.
    private func tilt(_ client: OpaquePointer) {
        guard fr_wants_tilt(client) else {
            if motion.isDeviceMotionActive { motion.stopDeviceMotionUpdates() }
            return
        }
        if !motion.isDeviceMotionActive {
            motion.deviceMotionUpdateInterval = 1.0 / 60
            motion.startDeviceMotionUpdates()
        }
        guard let down = motion.deviceMotion?.gravity else { return }
        // The sensor's axes are those of the device held upright.
        let (right, up) = switch view.window?.windowScene?.interfaceOrientation {
        case .landscapeLeft: (down.y, -down.x)
        case .portrait: (down.x, down.y)
        case .portraitUpsideDown: (-down.x, -down.y)
        default: (-down.y, down.x)
        }
        fr_tilt(client, Float(right), Float(up), Float(down.z))
    }

    /// What to do about a failure, next to the client's own "Try again".
    private func showRescue() {
        let ready = fr_ready(client)
        // The menu is out of reach when the world does not start, and with it the PC's and the earlier worlds.
        let failed = fr_world(client) == 4
        // Without the second a player whose own copy does not fit their world has no way to other files.
        let files = canCheckFiles || failed && download != nil
        let (chosen, checked, played) = (ready, ready || !files, !failed)
        let title = canCheckFiles ? "Check the files" : "Download the files"
        if check.title(for: .normal) != title { check.setTitle(title, for: .normal) }
        // Setting a stack's view to what it is already is not free.
        if choose.isHidden != chosen { choose.isHidden = chosen }
        if check.isHidden != checked { check.isHidden = checked }
        if world.isHidden != played { world.isHidden = played }
    }

    // MARK: Writing

    /// The game says whether a line is being written and where; the text and the caret lie exactly there.
    private func write(_ client: OpaquePointer) {
        let keyboard = view.bounds.maxY - view.keyboardLayoutGuide.layoutFrame.minY
        fr_keyboard(client, keyboard > view.safeAreaInsets.bottom + 1 ? Float(keyboard) : 0)
        let asked = fr_typing(client)
        var place = FRPlace()
        guard fr_line(client, &place) else {
            if line.isFirstResponder { line.resignFirstResponder() }
            return
        }
        let frame = CGRect(x: CGFloat(place.x), y: CGFloat(place.y), width: CGFloat(place.width), height: CGFloat(place.height))
        if line.frame != frame { line.frame = frame }
        if line.font?.pointSize != CGFloat(place.em) || letters == nil { line.font = font(client, CGFloat(place.em)) }
        if entry != place.entry { become(place.entry) }
        guard asked else { return }
        let text = fr_text(client)
        let now = text.map { String(cString: $0) } ?? ""
        fr_free_text(text)
        // The same text again would only move the caret.
        if line.text != now { line.text = now }
        line.isHidden = false
        line.becomeFirstResponder()
    }

    private func font(_ client: OpaquePointer, _ size: CGFloat) -> UIFont {
        if letters == nil, let file = fr_letters(client) {
            letters = CGDataProvider(url: URL(fileURLWithPath: String(cString: file)) as CFURL).flatMap { CGFont($0) }
            fr_free_text(file)
        }
        return letters.map { CTFontCreateWithGraphicsFont($0, size, nil, nil) as UIFont } ?? .systemFont(ofSize: size)
    }

    /// The keyboard for sentences (0), a first name (1), a last name (2), a word or a code (3) or a number (4).
    private func become(_ entry: UInt32) {
        self.entry = entry
        let talk = entry == 0
        line.returnKeyType = talk ? .send : entry == 1 ? .next : .done
        line.autocapitalizationType = talk ? .sentences : entry < 3 ? .words : .none
        line.autocorrectionType = talk ? .default : .no
        line.spellCheckingType = talk ? .default : .no
        if #available(iOS 17, *) { line.inlinePredictionType = talk ? .default : .no }
        // Unlike the number pad, this one has a return key.
        line.keyboardType = entry == 4 ? .numbersAndPunctuation : .default
        // An empty kind keeps the player's own contacts out of the suggestions.
        line.textContentType = talk ? nil : UITextContentType(rawValue: "")
        if line.isFirstResponder { line.reloadInputViews() }
    }

    /// The game goes to the next line or ends the writing.
    func textFieldShouldReturn(_ field: UITextField) -> Bool {
        if let client { fr_say(client, field.text ?? "") }
        return false
    }

    @objc private func edited() { if let client { fr_write(client, line.text ?? "") } }

    func textFieldDidEndEditing(_ field: UITextField) {
        field.isHidden = true
        // After return the game has the line already and ignores this one.
        if let client { fr_leave_line(client, field.text ?? "") }
    }

    // MARK: Fingers

    private func send(_ touches: Set<UITouch>, _ phase: UInt32) {
        guard let client else { return }
        for touch in touches {
            let at = touch.location(in: view)
            fr_touch(client, UInt64(UInt(bitPattern: ObjectIdentifier(touch))), phase, Float(at.x), Float(at.y))
        }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 0) }
    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 1) }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 2) }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { send(touches, 3) }

    // MARK: Game files

    /// The folder picked last time, the downloaded one, or the app's own.
    private func gameFolder() -> URL {
        var stale = false
        if let bookmark = UserDefaults.standard.data(forKey: Self.folderKey),
            let url = try? URL(resolvingBookmarkData: bookmark, bookmarkDataIsStale: &stale),
            url.startAccessingSecurityScopedResource() {
            folder = url
            // A stale bookmark still works, but may not the next time.
            if stale, let renewed = try? url.bookmarkData() {
                UserDefaults.standard.set(renewed, forKey: Self.folderKey)
            }
            return url
        }
        if let download, download.outdated { return download.root }
        return download?.current ?? FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    }

    /// `game`, or a place without a game while the player is asked about another release or missing files there.
    private func whole(_ game: URL) -> URL {
        lacking = nil
        guard let download, download.current != game, game != download.root,
            download.foreign(game) || download.lacks(game) != nil else { return game }
        lacking = game
        return download.root
    }

    /// The save and this device's keys: private to the app, unlike the game files.
    private func saveFolder() -> URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("solo", isDirectory: true).keptOutOfBackups()
    }

    /// Ask to download the files when there are none, or newer ones. Files the player brought are
    /// left alone.
    private func offerDownload(note: String? = nil) {
        guard let client, let download, folder == nil || lacking != nil, presentedViewController == nil else { return }
        // The files open when only the world did not start; that has its own screen.
        if fr_ready(client) || fr_world(client) == 4 { return }
        let offer = downloads(download, note: lacking == nil ? note : nil, own: lacking)
        // The first layout is too early to show another screen.
        DispatchQueue.main.async { [self] in
            // The files may have opened meanwhile, or another screen may be there.
            guard presentedViewController == nil, !fr_ready(client) else { return }
            link?.isPaused = true
            present(offer, animated: false)
        }
    }

    @discardableResult
    private func open(_ client: OpaquePointer, _ folder: String?) -> Bool {
        let found = fr_open(client, folder)
        showRescue()
        return found
    }

    /// Whether the app downloaded the files, and so can check them.
    var canCheckFiles: Bool { folder == nil && download?.current != nil }

    /// Read all downloaded files, bring the damaged ones again and open the game anew. For a player
    /// whose world does not start; the save is not touched. Who brought their own files is offered the app's.
    @discardableResult
    func checkFiles() -> Bool {
        guard let client, let download else { return false }
        // Nothing may play while its files are put right.
        checking = true
        fr_world_hold(client)
        link?.isPaused = true
        let note = "Your world does not start with your copy of the game. The app can use files of its own instead; yours stay as they are."
        let check = downloads(download, note: canCheckFiles ? nil : note, repair: download.current != nil)
        if presentedViewController == nil {
            present(check, animated: true)
        } else {
            dismiss(animated: false) { [self] in present(check, animated: false) }
        }
        return true
    }

    private func downloads(_ download: Download, note: String?, repair: Bool = false, own: URL? = nil) -> DownloadController {
        DownloadController(download, note: note, repair: repair, own: own) { [weak self] choice in
            guard let self, let client = self.client else { return }
            checking = false
            switch choice {
            case .filled, .without:
                lacking = nil
                open(client, own?.path)
                offerDownload()
            case .done:
                open(client, download.current?.path)
                // From now on the app's own files count, whatever folder was picked before.
                UserDefaults.standard.removeObject(forKey: Self.folderKey)
                folder?.stopAccessingSecurityScopedResource()
                (folder, lacking) = (nil, nil)
                download.tidy()
                offerDownload()
            case .older(let folder):
                open(client, folder.path)
                offerDownload()
            case .folder:
                // A check that was left has nothing to play with any more.
                open(client, whole(gameFolder()).path)
                pick()
            }
            resume()
        }
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { offerDownload() }

    private func pick() {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.folder])
        picker.delegate = self
        present(picker, animated: true)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let client, let url = urls.first, url.startAccessingSecurityScopedResource() else { return }
        let game = whole(url)
        let found = lacking != nil || open(client, game.path)
        // The client reads the files for as long as it runs, so access ends only with a new choice.
        if found, let bookmark = try? url.bookmarkData() {
            folder?.stopAccessingSecurityScopedResource()
            folder = url
            UserDefaults.standard.set(bookmark, forKey: Self.folderKey)
            if lacking != nil { offerDownload() }
        } else {
            url.stopAccessingSecurityScopedResource()
            offerDownload(note: "That folder does not have the game's client and server folders.")
        }
    }
}
