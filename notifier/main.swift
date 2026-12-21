// Application d'alertes de maTrUIx (~/Applications/maTrUIx.app), installée par
// scripts/install.sh.
//
// - `maTrUIx post <titre> <texte> <adresse>` : affiche une alerte (lancée par
//   le moteur). Le texte ne contient jamais celui d'un message.
// - Clic sur une alerte : macOS relance l'application, qui ouvre la cible dans
//   Rex par `~/.local/bin/matruix --rex-open <adresse>`, puis se ferme.
//
// Aucune icône dans le Dock (LSUIElement) ; aucune écoute réseau.

import AppKit
import UserNotifications

final class Alerts: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    var post: [String]?

    func applicationWillFinishLaunching(_ notification: Notification) {
        // Délégué posé avant la fin du lancement : la réponse au clic qui a
        // lancé l'application arrive juste après.
        UNUserNotificationCenter.current().delegate = self
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if let post {
            show(title: post[0], text: post[1], address: post[2])
        } else {
            // Lancée par un clic : attendre la réponse, sans traîner ensuite.
            DispatchQueue.main.asyncAfter(deadline: .now() + 10) { NSApp.terminate(nil) }
        }
    }

    func show(title: String, text: String, address: String) {
        let center = UNUserNotificationCenter.current()
        center.requestAuthorization(options: [.alert]) { granted, error in
            guard granted else {
                // Raison du refus sur la sortie d'erreur (jamais de contenu).
                FileHandle.standardError.write(
                    Data("alertes refusées : \(error.map { "\($0)" } ?? "non autorisées")\n".utf8))
                DispatchQueue.main.async { exit(2) }
                return
            }
            let content = UNMutableNotificationContent()
            content.title = title
            content.body = text
            content.userInfo = ["address": address]
            let request = UNNotificationRequest(
                identifier: UUID().uuidString, content: content, trigger: nil)
            center.add(request) { _ in
                DispatchQueue.main.async { NSApp.terminate(nil) }
            }
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler done: @escaping () -> Void
    ) {
        let info = response.notification.request.content.userInfo
        if response.actionIdentifier == UNNotificationDefaultActionIdentifier,
            let address = info["address"] as? String,
            address.hasPrefix("room/")
        {
            let matruix = FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent(".local/bin/matruix")
            let process = Process()
            process.executableURL = matruix
            process.arguments = ["--rex-open", address]
            try? process.run()
            process.waitUntilExit()
        }
        done()
        NSApp.terminate(nil)
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        done([.banner, .list])
    }
}

let arguments = CommandLine.arguments
let alerts = Alerts()
if arguments.count >= 5, arguments[1] == "post" {
    alerts.post = Array(arguments[2...4])
}
let app = NSApplication.shared
app.delegate = alerts
app.run()
