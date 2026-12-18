import Foundation
import NetworkExtension
import SystemExtensions

private let providerID = "io.github.timwedde.kestrel.tunnel"
public typealias StartCallback = @convention(c) (UInt16, UnsafePointer<CChar>?) -> Void

// The main queue owns the active request. Weak callbacks from superseded requests expire.
private var current: TunnelHost?

@_cdecl("kestrel_start_tunnel")
public func startTunnel(_ port: UInt16, _ token: UnsafePointer<CChar>, _ callback: @escaping StartCallback) {
    let secret = String(cString: token)
    DispatchQueue.main.async {
        current?.stop()
        current = TunnelHost(port, secret, callback)
        current?.activate()
    }
}

@_cdecl("kestrel_stop_tunnel")
public func stopTunnel(_ port: UInt16) {
    DispatchQueue.main.async {
        guard current?.port == port else { return }
        current?.stop()
        current = nil
    }
}

private final class TunnelHost: NSObject, OSSystemExtensionRequestDelegate {
    let port: UInt16
    var token: String
    let callback: StartCallback
    var manager: NETunnelProviderManager?
    var observer: NSObjectProtocol?

    init(_ port: UInt16, _ token: String, _ callback: @escaping StartCallback) {
        self.port = port
        self.token = token
        self.callback = callback
    }

    func activate() {
        let request = OSSystemExtensionRequest.activationRequest(forExtensionWithIdentifier: providerID, queue: .main)
        request.delegate = self
        OSSystemExtensionManager.shared.submitRequest(request)
    }

    func stop() {
        if let observer { NotificationCenter.default.removeObserver(observer) }
        manager?.connection.stopVPNTunnel()
    }

    func fail(_ message: String) {
        guard current === self else { return }
        current = nil
        message.withCString { callback(port, $0) }
    }

    func requestNeedsUserApproval(_ request: OSSystemExtensionRequest) {
        // macOS presents the approval UI and keeps the request pending.
    }

    func request(_ request: OSSystemExtensionRequest, actionForReplacingExtension existing: OSSystemExtensionProperties,
                 withExtension ext: OSSystemExtensionProperties) -> OSSystemExtensionRequest.ReplacementAction {
        current === self ? .replace : .cancel
    }

    func request(_ request: OSSystemExtensionRequest, didFailWithError error: Error) {
        fail("Could not activate Kestrel’s network extension. Run Kestrel from Applications and allow the extension in System Settings. \(error.localizedDescription)")
    }

    func request(_ request: OSSystemExtensionRequest, didFinishWithResult result: OSSystemExtensionRequest.Result) {
        guard current === self else { return }
        guard result == .completed else { return fail("Restart your Mac to finish installing Kestrel’s network extension.") }
        NETunnelProviderManager.loadAllFromPreferences { [weak self] managers, error in
            guard let self, current === self else { return }
            if let error { return self.fail("Couldn’t load VPN configurations. \(error.localizedDescription)") }
            let existing = managers?.first {
                ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == providerID
            }
            self.configure(existing)
        }
    }

    func configure(_ existing: NETunnelProviderManager?) {
        let vpn = existing ?? NETunnelProviderManager()
        manager = vpn
        // A new manager defaults to enabled even before it has a VPN protocol.
        if existing != nil && vpn.isEnabled {
            return start(vpn.connection)
        }
        let config = NETunnelProviderProtocol()
        config.providerBundleIdentifier = providerID
        config.serverAddress = "Kestrel"
        vpn.protocolConfiguration = config
        vpn.localizedDescription = "Kestrel"
        vpn.isEnabled = true
        vpn.saveToPreferences { [weak self] error in
            guard let self, current === self else { return }
            if let error { return self.fail("Couldn’t save the VPN configuration. \(error.localizedDescription)") }
            vpn.loadFromPreferences { [weak self] error in
                guard let self, current === self else { return }
                if let error { return self.fail("Couldn’t reload the VPN configuration. \(error.localizedDescription)") }
                self.start(vpn.connection)
            }
        }
    }

    func start(_ connection: NEVPNConnection) {
        // A previous connection may still be shutting down after a quick reconnect.
        if connection.status != .disconnected && connection.status != .invalid {
            observer = NotificationCenter.default.addObserver(forName: .NEVPNStatusDidChange,
                object: connection, queue: .main) { [weak self] _ in
                guard let self, current === self, let observer = self.observer,
                      connection.status == .disconnected || connection.status == .invalid else { return }
                NotificationCenter.default.removeObserver(observer)
                self.observer = nil
                self.start(connection)
            }
            connection.stopVPNTunnel()
            return
        }
        do {
            try connection.startVPNTunnel(options: ["port": String(port) as NSString, "token": token as NSString])
            token = ""
            callback(port, nil)
        } catch {
            fail("Couldn’t start the VPN. \(error.localizedDescription)")
        }
    }
}
