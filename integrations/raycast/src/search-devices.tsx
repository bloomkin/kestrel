import { Action, ActionPanel, Color, Icon, List, openExtensionPreferences } from "@raycast/api";
import { useLocalStorage } from "@raycast/utils";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { useEffect, useState } from "react";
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
          data.sort((a, b) => a.name.localeCompare(b.name));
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

export default function SearchDevices() {
  const { data, error } = useDevices();
  const {
    value: users = {},
    setValue: setUsers,
    isLoading: loadingUsers,
  } = useLocalStorage<Record<string, string>>("ssh-users", {});
  const [selected, setFilter] = useState("");
  const tailnets = ["", ...new Set(data?.map((d) => d.tailnet))].sort();
  const filter = tailnets.includes(selected) ? selected : "";
  const visible = data?.filter((d) => !filter || d.tailnet === filter);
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
      isLoading={(!data && !error) || loadingUsers}
      searchBarPlaceholder="Search by name, address, MagicDNS or tailnet…"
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
      {!loadingUsers &&
        visible &&
        [true, null, false].map((state) => (
          <List.Section key={String(state)}>
            {visible
              .filter((d) => d.online === state)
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
                      tooltip: status,
                      source: Icon.CircleFilled,
                      tintColor: online === null ? Color.SecondaryText : online ? Color.Green : Color.Red,
                    }}
                    accessories={routed ? [{ text: tailnet }] : [{ text: tailnet }, { text: "No Route" }]}
                    actions={
                      <ActionPanel>
                        <SSHActions address={ipv4} override={users[id]} save={save} available={available} />
                        {available && (
                          <Action.OpenInBrowser url={`http://${ipv4}`} shortcut={{ modifiers: ["ctrl"], key: "1" }} />
                        )}
                        <ActionPanel.Section>
                          <Action.CopyToClipboard
                            title="Copy IP Address"
                            content={ipv4}
                            shortcut={{ modifiers: ["ctrl"], key: "2" }}
                          />
                          <Action.CopyToClipboard title="Copy IPv6 Address" content={ipv6} />
                          {dns && (
                            <Action.CopyToClipboard
                              title="Copy MagicDNS Name"
                              content={dns}
                              shortcut={{ modifiers: ["ctrl"], key: "3" }}
                            />
                          )}
                          <Action.CopyToClipboard
                            title="Copy HTTPS URL"
                            shortcut={{ modifiers: ["ctrl"], key: "4" }}
                            content={`https://${dns || ipv4}`}
                          />
                        </ActionPanel.Section>
                        {actions}
                      </ActionPanel>
                    }
                  />
                );
              })}
          </List.Section>
        ))}
    </List>
  );
}
