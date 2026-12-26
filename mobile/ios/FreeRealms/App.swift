import UIKit

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private let game = GameController()

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        window.rootViewController = game
        window.makeKeyAndVisible()
        self.window = window
    }

    // Drawing from the background ends the app, so frames stop before it gets there.
    func sceneWillResignActive(_ scene: UIScene) { game.pause() }
    func sceneDidBecomeActive(_ scene: UIScene) { game.resume() }
    // The system may end the app from here on without a word.
    func sceneDidEnterBackground(_ scene: UIScene) { game.leave() }

    // The app may live on and get a new scene, with a delegate and a game of its own.
    func sceneDidDisconnect(_ scene: UIScene) {
        game.stop()
        window = nil
    }
}
