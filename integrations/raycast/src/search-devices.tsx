import { Action, ActionPanel, Color, Icon, List, openExtensionPreferences } from "@raycast/api";
import { useLocalStorage, usePromise } from "@raycast/utils";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { useState } from "react";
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
};

async function devices() {
  const { stdout } = await promisify(execFile)(
    "/Applications/Kestrel.app/Contents/MacOS/kestrel",
    ["devices", "--json"],
    { timeout: 10000, maxBuffer: 8 * 1024 * 1024 },
  );
  const peers: Device[] = JSON.parse(stdout);
  return peers.sort((a, b) => Number(b.online) - Number(a.online) || a.name.localeCompare(b.name));
}

export default function SearchDevices() {
  const { data = [], isLoading, error, revalidate } = usePromise(devices);
  const {
    value: users = {},
    setValue: setUsers,
    isLoading: loadingUsers,
  } = useLocalStorage<Record<string, string>>("ssh-users", {});
  const [filter, setFilter] = useState("");
  const tailnets = [...new Set(data.map((d) => d.tailnet))].sort();
  const actions = (
    <ActionPanel.Section>
      <Action
        title="Refresh Devices"
        icon={Icon.ArrowClockwise}
        shortcut={{ modifiers: ["cmd"], key: "r" }}
        onAction={async () => {
          await revalidate();
        }}
      />
      <Action title="Open Extension Preferences" icon={Icon.Gear} onAction={openExtensionPreferences} />
    </ActionPanel.Section>
  );

  return (
    <List
      isLoading={isLoading || loadingUsers}
      searchBarPlaceholder="Search by name, address, MagicDNS or tailnet…"
      searchBarAccessory={
        <List.Dropdown tooltip="Filter by Tailnet" value={filter} onChange={setFilter}>
          <List.Dropdown.Item title="All Tailnets" value="" />
          {tailnets.map((t) => (
            <List.Dropdown.Item key={t} title={t} value={t} />
          ))}
        </List.Dropdown>
      }
    >
      <List.EmptyView
        title={error ? "Could Not Load Devices" : "No Matching Devices"}
        description={error?.message}
        actions={<ActionPanel>{actions}</ActionPanel>}
      />
      {!loadingUsers &&
        !error &&
        data
          .filter((d) => !filter || d.tailnet === filter)
          .map(({ id, name, ipv4, ipv6, fqdn, online, routed, tailnet }) => {
            const available = routed && online !== false;
            const dns = fqdn?.replace(/\.$/, "");
            const status = online === null ? "Unknown" : online ? "Online" : "Offline";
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
                title={name}
                subtitle={ipv4}
                keywords={[ipv4, ipv6, dns ?? "", tailnet]}
                icon={{
                  source: Icon.CircleFilled,
                  tintColor: online === null ? Color.SecondaryText : online ? Color.Green : Color.Red,
                }}
                accessories={[{ text: tailnet }, { text: routed ? status : `${status} · No Route` }]}
                actions={
                  <ActionPanel>
                    <SSHActions address={ipv4} override={users[id]} save={save} available={available} />
                    {available && (
                      <Action.OpenInBrowser url={`http://${ipv4}`} shortcut={{ modifiers: ["cmd"], key: "1" }} />
                    )}
                    <ActionPanel.Section>
                      <Action.CopyToClipboard
                        title="Copy IP Address"
                        content={ipv4}
                        shortcut={{ modifiers: ["cmd"], key: "2" }}
                      />
                      <Action.CopyToClipboard title="Copy IPv6 Address" content={ipv6} />
                      {dns && (
                        <Action.CopyToClipboard
                          title="Copy MagicDNS Name"
                          content={dns}
                          shortcut={{ modifiers: ["cmd"], key: "3" }}
                        />
                      )}
                      <Action.CopyToClipboard
                        title="Copy HTTPS URL"
                        shortcut={{ modifiers: ["cmd"], key: "4" }}
                        content={`https://${dns || ipv4}`}
                      />
                    </ActionPanel.Section>
                    {actions}
                  </ActionPanel>
                }
              />
            );
          })}
    </List>
  );
}
