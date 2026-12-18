import {
  Action,
  ActionPanel,
  Alert,
  Color,
  confirmAlert,
  Icon,
  List,
  Keyboard,
} from "@raycast/api";
import { TailnetForm } from "./add-tailnet";
import { useSnapshot, useTailnetAction } from "./kestrel";

type Tailnet = {
  name: string;
  status: string;
  host: string | null;
  ip: string | null;
  devices: number;
  error: string | null;
};

export default function ManageTailnets() {
  const { data, error } = useSnapshot<{ tailnets: Tailnet[] }>("status");
  const { pending, cancel, run } = useTailnetAction();

  async function remove(name: string) {
    if (
      await confirmAlert({
        title: `Remove “${name}”?`,
        message:
          "This disconnects the tailnet and removes its saved sign-in from this Mac.",
        primaryAction: {
          title: "Remove",
          style: Alert.ActionStyle.Destructive,
        },
      })
    )
      await run(["remove", name], "Tailnet Removed");
  }

  const add = (
    <Action.Push
      title="Add Tailnet"
      icon={Icon.Plus}
      shortcut={Keyboard.Shortcut.Common.New}
      target={<TailnetForm />}
    />
  );
  const cancelAction = (
    <Action title="Cancel" icon={Icon.XMarkCircle} onAction={cancel} />
  );
  return (
    <List
      isLoading={pending || (!data && !error)}
      searchBarPlaceholder="Search tailnets…"
    >
      <List.EmptyView
        title={
          error
            ? "Could Not Load Tailnets"
            : data?.tailnets.length
              ? "No Matching Tailnets"
              : "No Tailnets"
        }
        description={error}
        actions={<ActionPanel>{pending ? cancelAction : add}</ActionPanel>}
      />
      {data?.tailnets.map(({ name, status, host, ip, devices, error }) => {
        const active = ["connected", "connecting", "sign_in"].includes(status);
        const color =
          status === "connected"
            ? Color.Green
            : error
              ? Color.Red
              : active
                ? Color.Yellow
                : Color.SecondaryText;
        return (
          <List.Item
            key={name}
            title={name}
            subtitle={error ?? [host, ip].filter(Boolean).join(" · ")}
            icon={{ source: Icon.CircleFilled, tintColor: color }}
            accessories={[
              { text: `${devices} device${devices === 1 ? "" : "s"}` },
              { tag: status.replaceAll("_", " ") },
            ]}
            actions={
              <ActionPanel>
                {pending ? (
                  cancelAction
                ) : (
                  <>
                    <Action.Push
                      title="Rename Tailnet"
                      icon={Icon.Pencil}
                      target={<TailnetForm current={name} />}
                    />
                    <Action
                      title={active ? "Disconnect" : "Connect"}
                      icon={Icon.Plug}
                      onAction={async () => {
                        await run(
                          [active ? "disconnect" : "connect", name],
                          active ? "Tailnet Disconnected" : "Tailnet Connected",
                        );
                      }}
                    />
                    {add}
                    <Action
                      title="Remove Tailnet"
                      icon={Icon.Trash}
                      style={Action.Style.Destructive}
                      onAction={() => remove(name)}
                    />
                  </>
                )}
              </ActionPanel>
            }
          />
        );
      })}
    </List>
  );
}
