import Foundation
import Network
import NetworkExtension

private enum TunnelError: Error {
    case invalidOptions, invalidSettings, invalidFrame, disconnected, timedOut, stopped
}

private struct Settings: Decodable {
    let ipv4: String
    let ipv6: String
    let peers: [String]
    let dnsDomains: [String]

    // Restrict both interface addresses and host routes to the Tailscale ranges.
    private func isIPv4(_ value: String) -> Bool {
        // Network accepts abbreviated IPv4 and leading zeros. Require unambiguous dotted decimal.
        guard let ip = IPv4Address(value), ip.rawValue.map(String.init).joined(separator: ".") == value else {
            return false
        }
        let bytes = ip.rawValue
        return bytes[0] == 100 && (bytes[1] & 0xc0) == 64
    }

    private func isIPv6(_ value: String) -> Bool {
        guard !value.contains("%"), !value.utf8.contains(0), let ip = IPv6Address(value) else { return false }
        return ip.rawValue.starts(with: [0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0])
    }

    func networkSettings() throws -> NEPacketTunnelNetworkSettings {
        guard isIPv4(ipv4), isIPv6(ipv6), !peers.isEmpty else { throw TunnelError.invalidSettings }
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "127.0.0.1")
        settings.mtu = 1280
        let mask = "255.255.255.255"
        var routes4 = [NEIPv4Route]()
        var routes6 = [NEIPv6Route]()
        for peer in peers {
            if isIPv4(peer) {
                routes4.append(NEIPv4Route(destinationAddress: peer, subnetMask: mask))
            } else if isIPv6(peer) {
                routes6.append(NEIPv6Route(destinationAddress: peer, networkPrefixLength: 128))
            } else {
                throw TunnelError.invalidSettings
            }
        }

        if !dnsDomains.isEmpty {
            // Only a single valid tailnet label under ts.net may select our resolver.
            let pattern = #"\A[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.ts\.net\z"#
            guard dnsDomains.allSatisfy({ $0.range(of: pattern, options: .regularExpression) != nil }) else {
                throw TunnelError.invalidSettings
            }
            let server = "100.100.100.100"
            routes4.append(NEIPv4Route(destinationAddress: server, subnetMask: mask))
            let dns = NEDNSSettings(servers: [server])
            // Resolve short names across all tailnets without trying them in order.
            dns.searchDomains = ["kestrel.internal"]
            dns.matchDomains = dnsDomains + ["kestrel.internal"]
            dns.matchDomainsNoSearch = true
            settings.dnsSettings = dns
        }

        // Omit an idle family entirely so an empty route list cannot capture traffic.
        if !routes4.isEmpty {
            let v4 = NEIPv4Settings(addresses: [ipv4], subnetMasks: [mask])
            v4.includedRoutes = routes4
            settings.ipv4Settings = v4
        }
        if !routes6.isEmpty {
            let v6 = NEIPv6Settings(addresses: [ipv6], networkPrefixLengths: [128])
            v6.includedRoutes = routes6
            settings.ipv6Settings = v6
        }
        return settings
    }
}

@objc(PacketTunnelProvider)
final class PacketTunnelProvider: NEPacketTunnelProvider {
    private let queue = DispatchQueue(label: "kestrel.tunnel")
    private var connection: NWConnection?
    private var starting: ((Error?) -> Void)?

    override func startTunnel(options: [String: NSObject]?, completionHandler: @escaping (Error?) -> Void) {
        guard let value = options?["port"] as? String, let number = UInt16(value),
              number > 0, let port = NWEndpoint.Port(rawValue: number),
              let token = options?["token"] as? String, token.utf8.count == 64,
              token.allSatisfy({ $0.isASCII && $0.isHexDigit }) else {
            completionHandler(TunnelError.invalidOptions)
            return
        }

        queue.async { [self] in
            guard self.connection == nil else {
                completionHandler(TunnelError.invalidOptions)
                return
            }
            let tcp = NWProtocolTCP.Options()
            tcp.noDelay = true
            let link = NWConnection(host: .ipv4(.loopback), port: port, using: NWParameters(tls: nil, tcp: tcp))
            self.connection = link
            self.starting = completionHandler
            link.stateUpdateHandler = { [weak self, weak link] state in
                guard let self = self, let link = link, self.connection === link else { return }
                switch state {
                case .failed(let error), .waiting(let error): self.fail(error)
                case .cancelled: self.fail(TunnelError.disconnected)
                default: break
                }
            }
            link.start(queue: self.queue)
            // Each side proves possession of a separate half of the single-use token.
            self.send(Data(token.utf8.prefix(32)), on: link) {
                self.receive(32, on: link) { proof in
                    guard proof == Data(token.utf8.suffix(32)) else {
                        self.fail(TunnelError.invalidOptions)
                        return
                    }
                    self.readFrame(link)
                }
            }
            self.queue.asyncAfter(deadline: .now() + 15) {
                if self.connection === link && self.starting != nil { self.fail(TunnelError.timedOut) }
            }
        }
    }

    override func stopTunnel(with reason: NEProviderStopReason, completionHandler: @escaping () -> Void) {
        queue.async {
            guard let link = self.connection else { completionHandler(); return }
            switch reason {
            case .userInitiated, .providerDisabled, .configurationDisabled, .configurationRemoved,
                 .authenticationCanceled, .superceded, .userLogout, .userSwitch, .appUpdate:
                // Distinguish an intentional stop from a dropped transport so
                // Kestrel respects disconnects made in System Settings.
                var completed = false
                let finish = {
                    guard !completed else { return }
                    completed = true
                    if self.connection === link { self.close(TunnelError.stopped) }
                    completionHandler()
                }
                link.send(content: Data([0, 0, 0, 1, 3]), completion: .contentProcessed { _ in finish() })
                self.queue.asyncAfter(deadline: .now() + 1) { finish() }
            default:
                self.close(TunnelError.stopped)
                completionHandler()
            }
        }
    }

    private func close(_ error: Error) {
        connection?.stateUpdateHandler = nil
        connection?.cancel()
        connection = nil
        starting?(error)
        starting = nil
    }

    private func fail(_ error: Error) {
        let running = starting == nil
        close(error)
        if running { cancelTunnelWithError(error) }
    }

    private func send(_ bytes: Data, on link: NWConnection, then next: @escaping () -> Void) {
        link.send(content: bytes, completion: .contentProcessed { error in
            guard self.connection === link else { return }
            if let error = error { self.fail(error) } else { next() }
        })
    }

    private func receive(_ count: Int, on link: NWConnection, then next: @escaping (Data) -> Void) {
        link.receive(minimumIncompleteLength: count, maximumLength: count) { data, _, eof, error in
            guard self.connection === link else { return }
            guard error == nil, !eof, let data = data, data.count == count else {
                self.fail(TunnelError.disconnected)
                return
            }
            next(data)
        }
    }

    private func readFrame(_ link: NWConnection) {
        receive(4, on: link) { header in
            let count = header.reduce(0) { ($0 << 8) | Int($1) }
            guard (2...1_048_576).contains(count) else {
                self.fail(TunnelError.invalidFrame)
                return
            }
            self.receive(count, on: link) { frame in
                let payload = frame.dropFirst()
                switch frame.first {
                case 0:
                    self.apply(payload, on: link)
                case 1 where self.starting == nil:
                    let family: Int32
                    switch payload[payload.startIndex] >> 4 {
                    case 4 where (20...65535).contains(payload.count): family = AF_INET
                    case 6 where (40...65575).contains(payload.count): family = AF_INET6
                    default: self.fail(TunnelError.invalidFrame); return
                    }
                    guard self.packetFlow.writePackets([payload], withProtocols: [NSNumber(value: family)]) else {
                        self.fail(TunnelError.disconnected)
                        return
                    }
                    self.readFrame(link)
                default: self.fail(TunnelError.invalidFrame)
                }
            }
        }
    }

    // Resume frame reads only after macOS finishes replacing the previous routes.
    private func apply(_ payload: Data, on link: NWConnection) {
        do {
            let settings = try JSONDecoder().decode(Settings.self, from: payload).networkSettings()
            setTunnelNetworkSettings(settings) { error in
                self.queue.async {
                    guard self.connection === link else { return }
                    if let error = error { self.fail(error); return }
                    self.send(Data([0, 0, 0, 1, 2]), on: link) {
                        if let complete = self.starting {
                            self.starting = nil
                            complete(nil)
                            self.readPackets(link)
                        }
                        self.readFrame(link)
                    }
                }
            }
        } catch {
            fail(TunnelError.invalidSettings)
        }
    }

    // Keep at most one packetFlow batch in flight.
    private func readPackets(_ link: NWConnection) {
        packetFlow.readPackets { [weak self] packets, _ in
            guard let self = self else { return }
            self.queue.async {
                guard self.connection === link else { return }
                var batch = Data()
                for packet in packets {
                    var size = UInt32(packet.count + 1).bigEndian
                    withUnsafeBytes(of: &size) { batch.append(contentsOf: $0) }
                    batch.append(1)
                    batch.append(packet)
                }
                self.send(batch, on: link) { self.readPackets(link) }
            }
        }
    }
}
