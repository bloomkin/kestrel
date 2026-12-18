import { Action, ActionPanel, Color, Icon, List, openExtensionPreferences } from "@raycast/api";
import { showFailureToast, useLocalStorage } from "@raycast/utils";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { useEffect, useState } from "react";
import { CustomizeActions, useCustomizations } from "./customize";
import { deviceIcon } from "./icons";
import { Copy } from "./copy";
import { SSHActions } from "./ssh";

type Device = {
  id: string;
  tailnet: string;
  name: string;
  ipv4: string;
  ipv6: string;
  fqdn: string | null;
  online: boolean | null;
  routed: boolean;
  os: string;
  osVersion: string;
  distro: string;
  deviceModel: string;
  container: boolean | null;
  desktop: boolean | null;
};

function useDevices() {
  const [snapshot, setSnapshot] = useState<{ data?: Device[]; error?: string }>({});
  useEffect(() => {
    const controller = new AbortController();
    let timer: NodeJS.Timeout;
    let previous: string | undefined;
    async function read() {
      try {
        const { stdout } = await promisify(execFile)(
          "/Applications/Kestrel.app/Contents/MacOS/kestrel",
          ["devices", "--json"],
          { signal: controller.signal, timeout: 5000, maxBuffer: 8 * 1024 * 1024 },
        );
        if (stdout !== previous) {
          const data: Device[] = JSON.parse(stdout);
          setSnapshot({ data });
          previous = stdout;
        }
      } catch {
        if (controller.signal.aborted) return;
        previous = undefined;
        setSnapshot({ error: "Open Kestrel in Applications. Search will reconnect automatically." });
      }
      if (!controller.signal.aborted) timer = setTimeout(read, 2000);
    }
    void read();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, []);
  return snapshot;
}

const palette = [Color.Blue, Color.Green, Color.Purple, Color.Magenta, Color.Orange, Color.Yellow];

// Raycast tags size to their text. Estimate SF Pro advances in points so
// narrow letters and wide capitals don't count as equally wide.
function labelWidth(name: string) {
  let width = 0;
  for (const c of name) {
    if ("Iijl| ".includes(c)) width += 4;
    else if ("frt1.-".includes(c)) width += 6;
    else if ("sxz".includes(c)) width += 8;
    else if ("bdgpqBPRSTYZ023456789".includes(c)) width += 10;
    else if ("ACDKVX".includes(c)) width += 11;
    else if ("GHNOQU".includes(c)) width += 12;
    else if ("MmwW".includes(c)) width += 14;
    else width += 9;
  }
  return width;
}

function tailnetBadges(tailnets: string[]) {
  const badges = new Map<string, { value: string; color: Color }>();
  const widths = tailnets.map(labelWidth);
  const widest = Math.max(0, ...widths);
  const used = new Set<Color>();
  for (const [i, name] of tailnets.entries()) {
    let index = 0;
    for (const char of name) index = (index * 31 + char.charCodeAt(0)) % palette.length;
    if (used.size === palette.length) used.clear();
    while (used.has(palette[index])) index = (index + 1) % palette.length;
    // Finish each inset with a thin space to account for Raycast’s tracking.
    const count = Math.round((widest - widths[i]) / (2 * 3.8));
    const pad = count ? "\u2005".repeat(count - 1) + "\u2009" : "";
    // Word joiners keep Raycast from trimming the outer spaces.
    const value = `\u2060${pad}${name}${pad}\u2060`;
    badges.set(name, { value, color: palette[index] });
    used.add(palette[index]);
  }
  return badges;
}

function deviceGroups(visible: Device[], history: string[], isPinned: (d: Device) => boolean, searching: boolean) {
  const pinned = searching ? [] : visible.filter(isPinned);
  const recent: Device[] = [];
  const remaining = new Map(visible.map((d) => [d.id, d]));
  for (const device of pinned) remaining.delete(device.id);
  if (!searching) {
    for (const id of history) {
      const device = remaining.get(id);
      if (!device) continue;
      recent.push(device);
      remaining.delete(id);
      if (recent.length === 5) break;
    }
  }

  // Native sections support both Command-arrow navigation and online-first fuzzy search.
  const devices = [...remaining.values()];
  const sections = [true, null, false]
    .map((state) => ({ key: String(state), devices: devices.filter((d) => d.online === state) }))
    .filter((section) => section.devices.length);
  return [
    { key: "pinned", title: "Pinned", devices: pinned },
    { key: "recent", title: "Recent", devices: recent },
    ...sections.map((section, index) => ({
      ...section,
      title: index === 0 && (pinned.length || recent.length) ? "All Devices" : undefined,
    })),
  ];
}

export default function SearchDevices() {
  const { data, error } = useDevices();
  const {
    value: users = {},
    setValue: setUsers,
    isLoading: loadingUsers,
  } = useLocalStorage<Record<string, string>>("ssh-users", {});
  const { customizations, isLoading: loadingCustomizations, save: saveCustomization } = useCustomizations();
  const {
    value: history = [],
    setValue: setHistory,
    isLoading: loadingHistory,
  } = useLocalStorage<string[]>("recent-devices", []);
  const [searching, setSearching] = useState(false);
  const [selected, setFilter] = useState("");
  const tailnets = ["", ...new Set(data?.map((d) => d.tailnet))].sort();
  const filter = tailnets.includes(selected) ? selected : "";
  const badges = tailnetBadges(tailnets.slice(1));
  const title = (d: Device) => customizations[d.id]?.alias || d.name;
  const visible = data
    ?.filter((d) => !filter || d.tailnet === filter)
    .sort((a, b) => title(a).localeCompare(title(b), undefined, { numeric: true }));
  const groups = deviceGroups(visible ?? [], history, (d) => !!customizations[d.id]?.pinned, searching);
  const loading = loadingUsers || loadingCustomizations || loadingHistory;
  const actions = (
    <ActionPanel.Section>
      <ActionPanel.Submenu title="Filter by Tailnet" icon={Icon.Filter} shortcut={{ modifiers: ["cmd"], key: "t" }}>
        {tailnets.map((t) => (
          <Action
            key={t}
            title={t || "All Tailnets"}
            icon={t === filter ? Icon.Check : undefined}
            onAction={() => setFilter(t)}
          />
        ))}
      </ActionPanel.Submenu>
      <Action title="Open Extension Preferences" icon={Icon.Gear} onAction={openExtensionPreferences} />
    </ActionPanel.Section>
  );

  return (
    <List
      filtering={{ keepSectionOrder: true }}
      onSearchTextChange={(text) => setSearching(text.trim().length > 0)}
      isLoading={(!data && !error) || loading}
      searchBarPlaceholder="Search devices…"
      searchBarAccessory={
        <List.Dropdown tooltip="Filter by Tailnet (⌘T)" value={filter} onChange={setFilter}>
          {tailnets.map((t) => (
            <List.Dropdown.Item key={t} title={t || "All Tailnets"} value={t} />
          ))}
        </List.Dropdown>
      }
    >
      <List.EmptyView
        title={error ? "Could Not Load Devices" : "No Matching Devices"}
        description={error}
        actions={<ActionPanel>{actions}</ActionPanel>}
      />
      {!loading &&
        groups.map(({ key, title: sectionTitle, devices }) =>
          devices?.length ? (
            <List.Section key={key} title={sectionTitle}>
              {devices.map((device) => {
                const { id, name, ipv4, ipv6, fqdn, online, routed, tailnet } = device;
                const current = customizations[id];
                const available = routed && online !== false;
                const dns = fqdn?.replace(/\.$/, "");
                const accessories: List.Item.Accessory[] = [];
                if (searching && current?.pinned) accessories.push({ icon: Icon.Pin, tooltip: "Pinned" });
                if (!routed) accessories.push({ text: "No Route" });
                accessories.push({ text: ipv4, tooltip: dns || name });
                if (!filter) accessories.push({ tag: badges.get(tailnet)! });
                async function onUsed() {
                  if (history[0] === id) return;
                  try {
                    await setHistory([id, ...history.filter((previous) => previous !== id)]);
                  } catch (error) {
                    await showFailureToast(error, { title: "Could Not Save Recent Device" });
                  }
                }
                async function save(username?: string) {
                  const next = { ...users };
                  if (username) next[id] = username;
                  else delete next[id];
                  await setUsers(next);
                }
                return (
                  <List.Item
                    key={id}
                    id={id}
                    title={title(device)}
                    keywords={[name, ipv4, ipv6, dns ?? "", tailnet]}
                    icon={deviceIcon(device, current?.icon)}
                    accessories={accessories}
                    actions={
                      <ActionPanel>
                        <SSHActions
                          onUsed={onUsed}
                          address={ipv4}
                          override={users[id]}
                          save={save}
                          available={available}
                        />
                        {available && (
                          <Action.OpenInBrowser
                            onOpen={onUsed}
                            url={`http://${ipv4}`}
                            shortcut={{ modifiers: ["ctrl"], key: "1" }}
                          />
                        )}
                        <ActionPanel.Section>
                          <Copy
                            onUsed={onUsed}
                            title="Copy IP Address"
                            content={ipv4}
                            shortcut={{ modifiers: ["ctrl"], key: "2" }}
                          />
                          <Copy onUsed={onUsed} title="Copy IPv6 Address" content={ipv6} />
                          {dns && (
                            <Copy
                              onUsed={onUsed}
                              title="Copy MagicDNS Name"
                              content={dns}
                              shortcut={{ modifiers: ["ctrl"], key: "3" }}
                            />
                          )}
                          <Copy
                            onUsed={onUsed}
                            title="Copy HTTPS URL"
                            shortcut={{ modifiers: ["ctrl"], key: "4" }}
                            content={`https://${dns || ipv4}`}
                          />
                        </ActionPanel.Section>
                        <CustomizeActions id={id} name={name} current={current} save={saveCustomization} />
                        {actions}
                      </ActionPanel>
                    }
                  />
                );
              })}
            </List.Section>
          ) : null,
        )}
    </List>
  );
}
