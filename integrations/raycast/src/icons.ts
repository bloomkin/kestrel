import { Color } from "@raycast/api";

type Device = {
  os: string | null;
  osVersion: string | null;
  distro: string | null;
  deviceModel: string | null;
  container: boolean | null;
  online: boolean | null;
};

const titles = {
  apple: "macOS",
  "microsoft-windows": "Windows",
  linux: "Linux",
  cellphone: "iPhone",
  android: "Android",
  freebsd: "FreeBSD",
  "cube-outline": "Container",
  monitor: "Computer",
  server: "Server",
  "raspberry-pi": "Raspberry Pi",
  nvidia: "NVIDIA Jetson",
  nas: "NAS",
  "expansion-card": "GPU Server",
  alpinelinux: "Alpine Linux",
  archlinux: "Arch Linux",
  centos: "CentOS",
  debian: "Debian",
  fedora: "Fedora",
  "linux-mint": "Linux Mint",
  nix: "NixOS",
  opensuse: "openSUSE",
  ubuntu: "Ubuntu",
};

export const iconOptions = Object.entries(titles).map(([value, title]) => ({
  value,
  title,
  icon: { source: `devices/${value}.svg`, tintColor: Color.PrimaryText },
}));

function detect({
  container,
  deviceModel,
  distro,
  os,
}: Device): keyof typeof titles {
  if (container) return "cube-outline";
  const model = deviceModel ?? "";
  if (/raspberry pi/i.test(model)) return "raspberry-pi";
  if (/\bjetson\b/i.test(model)) return "nvidia";
  if (/\b(synology|qnap|truenas)\b/i.test(`${model} ${distro}`)) return "nas";

  const platform = os?.toLowerCase();
  if (platform === "macos" || platform === "darwin") return "apple";
  if (platform === "windows") return "microsoft-windows";
  if (platform === "ios" || platform === "ipados") return "cellphone";
  if (platform === "android") return "android";
  if (platform === "freebsd") return "freebsd";

  const distribution = distro?.toLowerCase().replace(/[ -]/g, "") ?? "";
  if (distribution.startsWith("alpine")) return "alpinelinux";
  if (distribution === "arch" || distribution.startsWith("archlinux"))
    return "archlinux";
  if (distribution.startsWith("nixos")) return "nix";
  if (distribution.startsWith("linuxmint")) return "linux-mint";
  for (const id of [
    "ubuntu",
    "debian",
    "fedora",
    "centos",
    "opensuse",
  ] as const) {
    if (distribution.startsWith(id)) return id;
  }
  return platform === "linux" ? "linux" : "monitor";
}

export function deviceIcon(device: Device, override?: string) {
  const id =
    override && Object.hasOwn(titles, override) ? override : detect(device);
  const { online, os, osVersion, distro, deviceModel, container } = device;
  const tintColor =
    online === null ? "#E9A323" : online ? Color.Green : Color.SecondaryText;
  const status =
    online === null ? "Status unknown" : online ? "Online" : "Offline";
  const platform = [os, osVersion].filter(Boolean).join(" ");
  const tooltip = [
    status,
    platform,
    distro,
    deviceModel,
    container && "Container",
  ]
    .filter(Boolean)
    .join(" · ");
  return { value: { source: `devices/${id}.svg`, tintColor }, tooltip };
}
