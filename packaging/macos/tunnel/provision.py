# /// script
# requires-python = ">=3.10"
# dependencies = []
# ///
import os
import plistlib
import shutil
import subprocess
import sys
from pathlib import Path

app, tunnel = map(Path, sys.argv[1:])
host_info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
host_id = host_info["CFBundleIdentifier"]
tunnel_id = tunnel.stem
network = "com.apple.developer.networking.networkextension"
install = "com.apple.developer.system-extension.install"
provider = "packet-tunnel-provider-systemextension"


def provision(bundle, profile, bundle_id):
    path = os.environ[profile]
    data = plistlib.loads(subprocess.check_output(["security", "cms", "-D", "-i", path]))
    allowed = data["Entitlements"]
    team = data["TeamIdentifier"][0]
    app_id = "com.apple.application-identifier"
    if (
        allowed.get(app_id) != f"{team}.{bundle_id}"
        or provider not in allowed.get(network, [])
        or (bundle == app and not allowed.get(install))
        or not data.get("ProvisionsAllDevices")
    ):
        sys.exit(f"Expected a Developer ID profile for {bundle_id} with the required capabilities")
    shutil.copyfile(path, bundle / "Contents/embedded.provisionprofile")
    return {
        app_id: allowed[app_id],
        "com.apple.developer.team-identifier": team,
        network: [provider],
    }


host = provision(app, "MACOS_APP_PROFILE", host_id)
extension = provision(tunnel, "MACOS_TUNNEL_PROFILE", tunnel_id)
if host["com.apple.developer.team-identifier"] != extension["com.apple.developer.team-identifier"]:
    sys.exit("Host and tunnel must use the same signing team")
host[install] = True
group = extension["com.apple.application-identifier"]
extension["com.apple.security.application-groups"] = [group]
extension["com.apple.security.app-sandbox"] = True
extension["com.apple.security.network.client"] = True
(app.parent / "host.entitlements").write_bytes(plistlib.dumps(host))
(app.parent / "tunnel.entitlements").write_bytes(plistlib.dumps(extension))

info = {
    "CFBundleExecutable": tunnel_id,
    "CFBundleIdentifier": tunnel_id,
    "CFBundleName": "Kestrel Tunnel",
    "CFBundlePackageType": "SYSX",
    "CFBundleVersion": host_info["CFBundleVersion"],
    "CFBundleShortVersionString": host_info["CFBundleShortVersionString"],
    "LSMinimumSystemVersion": host_info["LSMinimumSystemVersion"],
    "NSSystemExtensionUsageDescription": "Kestrel routes connections to your Tailscale devices.",
    "NetworkExtension": {
        "NEMachServiceName": f"{group}.service",
        "NEProviderClasses": {"com.apple.networkextension.packet-tunnel": "PacketTunnelProvider"},
    },
}
(tunnel / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
