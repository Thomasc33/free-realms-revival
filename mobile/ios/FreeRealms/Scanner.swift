import AVFoundation
import UIKit

/// The camera, looking for the code that the PC shows. The code is a secret: it goes to `found` and
/// nowhere else.
final class ScannerView: UIView, AVCaptureMetadataOutputObjectsDelegate {
    enum Trouble { case refused, missing }

    /// Every transfer code starts like this (`savesync/README.md`).
    private static let start = "FRW1/"

    private let found: (String) -> Void
    private let other: () -> Void
    private let session = AVCaptureSession()
    private let queue = DispatchQueue(label: "camera")

    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
    private var preview: AVCaptureVideoPreviewLayer? { layer as? AVCaptureVideoPreviewLayer }

    /// `other` is told of a code that is not ours.
    init(found: @escaping (String) -> Void, other: @escaping () -> Void) {
        self.found = found
        self.other = other
        super.init(frame: .zero)
        backgroundColor = .black
        layer.cornerRadius = 12
        layer.masksToBounds = true
        isAccessibilityElement = true
        accessibilityLabel = "Camera"
    }

    required init?(coder: NSCoder) { fatalError("made in code only") }

    /// Ask for the camera if need be, and look. `trouble` says when that cannot be.
    func look(trouble: @escaping (Trouble) -> Void) {
        AVCaptureDevice.requestAccess(for: .video) { [weak self] allowed in
            DispatchQueue.main.async {
                guard let self else { return }
                if !allowed { return trouble(.refused) }
                if !self.begin() { trouble(.missing) }
            }
        }
    }

    private func begin() -> Bool {
        let output = AVCaptureMetadataOutput()
        guard let camera = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: camera),
            session.canAddInput(input), session.canAddOutput(output)
        else { return false }
        session.addInput(input)
        session.addOutput(output)
        guard output.availableMetadataObjectTypes.contains(.qr) else { return false }
        output.metadataObjectTypes = [.qr]
        output.setMetadataObjectsDelegate(self, queue: .main)
        preview?.session = session
        preview?.videoGravity = .resizeAspectFill
        turn()
        queue.async { [session] in session.startRunning() }
        return true
    }

    func stop() {
        queue.async { [session] in session.stopRunning() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        turn()
    }

    private func turn() {
        guard let connection = preview?.connection, connection.isVideoOrientationSupported else { return }
        connection.videoOrientation = switch window?.windowScene?.interfaceOrientation {
        case .landscapeLeft: .landscapeLeft
        case .portrait: .portrait
        case .portraitUpsideDown: .portraitUpsideDown
        default: .landscapeRight
        }
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
        let codes = objects.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }
        if let code = codes.first(where: { $0.uppercased().hasPrefix(Self.start) }) {
            output.setMetadataObjectsDelegate(nil, queue: nil)
            stop()
            found(code)
        } else if !codes.isEmpty {
            other()
        }
    }
}
