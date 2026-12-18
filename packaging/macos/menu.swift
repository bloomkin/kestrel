import AppKit
import ServiceManagement

private struct Snapshot: Decodable {
    let tailnets: [Tailnet]
    let offline, canAdd: Bool
    let error, routingError: String?
}

private struct Tailnet: Decodable {
    enum State: String, Decodable { case connected, disconnected, connecting, signIn, failed }
    let id, count: Int
    let name, alias, device, error: String?
    let state: State

    var title: String { alias ?? name ?? device ?? "New Tailnet" }

    var status: String {
        switch state {
        case .connected: return count == 1 ? "1 device" : "\(count) devices"
        case .connecting: return "Connecting…"
        case .disconnected: return "Disconnected"
        case .signIn: return "Sign In"
        case .failed: return "Failed"
        }
    }
}

public typealias MenuCallback = @convention(c) (UnsafePointer<CChar>) -> Void
public typealias StartUpdater = @convention(c) () -> Bool
public typealias CheckUpdates = @convention(c) () -> Void

private var controller: MenuController?

@_cdecl("kestrel_run_menu")
public func runMenu(_ callback: @escaping MenuCallback, _ start: @escaping StartUpdater,
                    _ check: @escaping CheckUpdates) {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    controller = MenuController(callback, start, check)
    app.delegate = controller
    app.run()
}

@_cdecl("kestrel_update_menu")
public func updateMenu(_ bytes: UnsafeRawPointer, _ length: Int) {
    let data = Data(bytes: bytes, count: length)
    DispatchQueue.main.async {
        do {
            controller?.snapshot = try JSONDecoder().decode(Snapshot.self, from: data)
        } catch {
            NSLog("Could not decode Kestrel menu: %@", error.localizedDescription)
        }
    }
}

@_cdecl("kestrel_open_url")
public func openURL(_ string: UnsafePointer<CChar>) -> Bool {
    autoreleasepool {
        guard let url = URL(string: String(cString: string)) else { return false }
        return NSWorkspace.shared.open(url)
    }
}

private final class Item: NSMenuItem {
    let performAction: () -> Void

    init(_ title: String, _ action: @escaping () -> Void) {
        performAction = action
        super.init(title: title, action: #selector(invoke), keyEquivalent: "")
        target = self
    }

    required init(coder: NSCoder) { fatalError() }
    @objc private func invoke() { performAction() }
}

private final class MenuController: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private let callback: MenuCallback
    private let start: StartUpdater
    private let check: CheckUpdates
    private var updates = false
    var snapshot: Snapshot?

    init(_ callback: @escaping MenuCallback, _ start: @escaping StartUpdater, _ check: @escaping CheckUpdates) {
        self.callback = callback
        self.start = start
        self.check = check
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Monochrome silhouette from Kestrel.icon with the eye cut out.
        let svg = """
        <svg xmlns="http://www.w3.org/2000/svg" width="22" height="18" viewBox="0 0 345 275">
          <path fill-rule="evenodd" d="M17 53C88 68 111 2 202 5C261 5 328 49 321 88C338 100 341 131 321 148L315 135C257 135 222 201 237 260C169 214 89 148 8 173Q44 130 93 93Q39 89 17 53Z M205 52Q249 51 295 88C282 139 204 117 205 52Z"/>
        </svg>
        """
        let icon = NSImage(data: Data(svg.utf8))!
        icon.isTemplate = true
        item.button?.image = icon
        item.button?.toolTip = "Kestrel"
        item.button?.setAccessibilityLabel("Kestrel")
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        // Give the alert text fields standard editing shortcuts in this accessory app.
        let main = NSMenu()
        main.addItem(withTitle: "", action: nil, keyEquivalent: "").submenu = NSMenu()
        let edit = NSMenu(title: "Edit")
        for (title, key) in [("Cut", "x"), ("Copy", "c"), ("Paste", "v"), ("Select All", "a")] {
            let action = title == "Select All" ? "selectAll:" : title.lowercased() + ":"
            edit.addItem(withTitle: title, action: NSSelectorFromString(action), keyEquivalent: key)
        }
        main.addItem(withTitle: "", action: nil, keyEquivalent: "").submenu = edit
        NSApp.mainMenu = main
        updates = start()
        send("Ready")
    }

    private func send(_ action: Any) {
        let data = try! JSONSerialization.data(withJSONObject: action, options: .fragmentsAllowed)
        String(decoding: data, as: UTF8.self).withCString { callback($0) }
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        if let snapshot {
            if snapshot.offline { menu.addItem(withTitle: "Offline", action: nil, keyEquivalent: "") }
            if let error = snapshot.error {
                menu.addItem(Item("Kestrel Error…") { showError(error) })
            }
            if let error = snapshot.routingError {
                menu.addItem(Item("Routing Failed…") { showError(error) })
                menu.addItem(Item("Retry Routing") { self.send("RetryRouting") })
            }
            for tailnet in snapshot.tailnets {
                let status = snapshot.offline && tailnet.state == .connected ? "Offline" : tailnet.status
                let row = menu.addItem(withTitle: "\(tailnet.title) — \(status)", action: nil, keyEquivalent: "")
                row.submenu = actions(for: tailnet)
            }
        }
        if snapshot?.canAdd == true {
            menu.addItem(Item("Add Tailnet…") { self.edit(nil) })
        }
        menu.addItem(Item("Search Devices in Raycast") {
            if !openURL("raycast://extensions/timwedde/kestrel/search-devices") {
                showError("Install Raycast and the Kestrel extension to search devices.")
            }
        })
        menu.addItem(.separator())
        if #available(macOS 13, *) {
            let login = Item("Launch at Login") { self.toggleLogin() }
            switch SMAppService.mainApp.status {
            case .enabled: login.state = .on
            case .requiresApproval: login.state = .mixed
            default: break
            }
            menu.addItem(login)
        }
        if updates { menu.addItem(Item("Check for Updates…") { self.check() }) }
        let quit = Item("Quit Kestrel") { NSApp.terminate(nil) }
        quit.keyEquivalent = "q"
        menu.addItem(quit)
    }

    private func actions(for tailnet: Tailnet) -> NSMenu {
        let menu = NSMenu()
        func add(_ title: String, _ action: String) {
            menu.addItem(Item(title) { self.send([action: tailnet.id]) })
        }
        if let error = tailnet.error {
            menu.addItem(Item("Connection Failed…") { showError(error) })
        }
        switch tailnet.state {
        case .signIn:
            add("Sign In…", "SignIn")
            add("Cancel", "Cancel")
        case .connecting: add("Cancel", "Cancel")
        case .connected: add("Disconnect", "Disconnect")
        case .disconnected, .failed:
            add("Reconnect", "Reconnect")
            if tailnet.state == .failed {
                add(tailnet.name == nil ? "Cancel" : "Disconnect", "Disconnect")
            }
        }
        if tailnet.name != nil {
            menu.addItem(Item("Rename…") { self.edit(tailnet) })
        }
        if tailnet.state == .disconnected {
            menu.addItem(.separator())
            menu.addItem(Item("Forget Tailnet…") {
                let alert = NSAlert()
                alert.messageText = "Forget \(tailnet.title)?"
                alert.informativeText = "This removes the tailnet from this Mac. You’ll need to sign in again to reconnect."
                alert.addButton(withTitle: "Cancel")
                alert.addButton(withTitle: "Forget").hasDestructiveAction = true
                NSApp.activate(ignoringOtherApps: true)
                if alert.runModal() == .alertSecondButtonReturn {
                    self.send(["Forget": tailnet.id])
                }
            })
        }
        return menu
    }

    private func edit(_ tailnet: Tailnet?) {
        let alert = NSAlert()
        alert.messageText = tailnet == nil ? "Add Tailnet" : "Rename Tailnet"
        alert.addButton(withTitle: tailnet == nil ? "Sign In" : "Save")
        alert.addButton(withTitle: "Cancel")
        let form = NSStackView()
        form.orientation = .vertical
        form.alignment = .leading
        func field(_ label: String, _ value: String) -> NSTextField {
            form.addArrangedSubview(NSTextField(labelWithString: label))
            let field = NSTextField(string: value)
            field.usesSingleLineMode = true
            field.setAccessibilityLabel(label)
            field.widthAnchor.constraint(equalToConstant: 300).isActive = true
            form.addArrangedSubview(field)
            return field
        }
        let hostname = ProcessInfo.processInfo.hostName.components(separatedBy: ".")[0]
        let device = tailnet == nil ? field("Device name", hostname) : nil
        let alias = field("Friendly name (optional)", tailnet?.alias ?? "")
        alias.placeholderString = tailnet?.name ?? "Use tailnet domain"
        device?.nextKeyView = alias
        form.setFrameSize(form.fittingSize)
        alert.accessoryView = form
        alert.window.initialFirstResponder = device ?? alias
        NSApp.activate(ignoringOtherApps: true)
        while alert.runModal() == .alertFirstButtonReturn {
            let name = alias.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            var values: [String: Any] = [:]
            if !name.isEmpty { values["alias"] = name }
            if let tailnet {
                values["id"] = tailnet.id
                send(["Rename": values])
            } else if let device {
                let host = device.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                guard host.range(of: "^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?$", options: .regularExpression) != nil else {
                    alert.informativeText = "Use 1–63 letters, digits or interior hyphens for the device name."
                    device.selectText(nil)
                    continue
                }
                values["device"] = host
                send(["Add": values])
            }
            break
        }
    }

    @available(macOS 13, *)
    private func toggleLogin() {
        let service = SMAppService.mainApp
        do {
            if service.status == .enabled {
                try service.unregister()
            } else {
                if service.status != .requiresApproval { try service.register() }
                if service.status == .requiresApproval { SMAppService.openSystemSettingsLoginItems() }
            }
        } catch {
            showError(error.localizedDescription)
        }
    }
}

private func showError(_ message: String) {
    let alert = NSAlert()
    alert.messageText = "Kestrel"
    alert.informativeText = message
    NSApp.activate(ignoringOtherApps: true)
    alert.runModal()
}
