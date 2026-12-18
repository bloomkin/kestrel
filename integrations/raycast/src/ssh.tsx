import {
  Action,
  ActionPanel,
  closeMainWindow,
  Form,
  getPreferenceValues,
  Icon,
  useNavigation,
  Keyboard,
} from "@raycast/api";
import { runAppleScript, showFailureToast } from "@raycast/utils";
import { useState } from "react";
import { Copy } from "./copy";
import { isIPv4 } from "node:net";

const scripts = {
  Terminal: "do script sshCommand",
  iTerm: "create window with default profile command sshCommand",
  Ghostty: `set config to new surface configuration
    set command of config to sshCommand
    new window with configuration config`,
};

function sshCommand(username: string, address: string) {
  if (!isIPv4(address) || !/^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$/.test(username))
    return;
  return `ssh ${username}@${address}`;
}

async function connect(command: string) {
  const { terminal } = getPreferenceValues<Preferences>();
  try {
    await closeMainWindow();
    await runAppleScript(
      `on run argv
    set sshCommand to item 1 of argv
    tell application "${terminal}"
      ${scripts[terminal]}
      activate
    end tell
    end run`,
      [command],
    );
    return true;
  } catch (error) {
    await showFailureToast(error, { title: `Could not open ${terminal}` });
    return false;
  }
}

type SSHProps = {
  onUsed: () => Promise<void>;
  address: string;
  username: string;
  save: (username?: string) => Promise<void>;
};

function SSHForm({ address, username, save, onUsed }: SSHProps) {
  const [error, setError] = useState<string>();
  const { pop } = useNavigation();
  async function submit(values: { username: string; remember: boolean }) {
    const user = values.username.trim();
    const command = sshCommand(user, address);
    if (!command) {
      setError(
        "Enter a username using letters, numbers, underscores, dots or hyphens.",
      );
      return;
    }
    if (values.remember) await save(user);
    if (await connect(command)) {
      await onUsed();
      pop();
    }
  }

  return (
    <Form
      navigationTitle={`SSH to ${address}`}
      actions={
        <ActionPanel>
          <Action.SubmitForm
            title="Connect"
            icon={Icon.Terminal}
            onSubmit={submit}
          />
        </ActionPanel>
      }
    >
      <Form.TextField
        id="username"
        title="Username"
        defaultValue={username}
        error={error}
        onChange={() => setError(undefined)}
      />
      <Form.Checkbox id="remember" label="Remember for this device" />
    </Form>
  );
}

export function SSHActions({
  address,
  override,
  onUsed,
  save,
  available,
}: Omit<SSHProps, "username"> & { override?: string; available: boolean }) {
  const username =
    override || getPreferenceValues<Preferences>().username?.trim() || "root";
  const command = sshCommand(username, address);
  return (
    <>
      {available && command && (
        <Action
          title={`SSH as ${username}`}
          icon={Icon.Terminal}
          onAction={async () => {
            if (await connect(command)) await onUsed();
          }}
        />
      )}
      {available && (
        <Action.Push
          title="SSH as…"
          icon={Icon.Person}
          shortcut={Keyboard.Shortcut.Common.Duplicate}
          target={
            <SSHForm
              onUsed={onUsed}
              address={address}
              username={username}
              save={save}
            />
          }
        />
      )}
      {command && (
        <Copy
          onUsed={onUsed}
          title="Copy SSH Command"
          shortcut={Keyboard.Shortcut.Common.Copy}
          content={command}
        />
      )}
      {override && (
        <Action
          title="Reset SSH Username"
          icon={Icon.Undo}
          onAction={() => save()}
        />
      )}
    </>
  );
}
