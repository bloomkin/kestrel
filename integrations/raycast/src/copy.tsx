import { Action, Icon, Keyboard, showToast, Toast } from "@raycast/api";
import { showFailureToast } from "@raycast/utils";
import { execFileSync } from "node:child_process";

type CopyProps = {
  onUsed: () => Promise<void>;
  title: string;
  content: string;
  shortcut?: Keyboard.Shortcut;
};

export function Copy({ title, content, shortcut, onUsed }: CopyProps) {
  async function copy() {
    try {
      // Write plain text directly to the macOS pasteboard and leave the list open.
      execFileSync("/usr/bin/pbcopy", { input: content, timeout: 2000 });
      await Promise.all([
        onUsed(),
        showToast({
          style: Toast.Style.Success,
          title: "Copied",
          message: content,
        }),
      ]);
    } catch (error) {
      await showFailureToast(error, { title: "Could Not Copy" });
    }
  }

  return (
    <Action
      title={title}
      icon={Icon.Clipboard}
      shortcut={shortcut}
      onAction={copy}
    />
  );
}
