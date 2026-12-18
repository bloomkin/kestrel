import {
  Action,
  ActionPanel,
  Form,
  Icon,
  popToRoot,
  useNavigation,
} from "@raycast/api";
import { useState } from "react";
import { useTailnetAction } from "./kestrel";

export default function AddTailnet() {
  return <TailnetForm standalone />;
}

export function TailnetForm({
  current,
  standalone,
}: {
  current?: string;
  standalone?: boolean;
}) {
  const { pop } = useNavigation();
  const { run, pending, cancel } = useTailnetAction();
  const [error, setError] = useState<string>();
  const title = current ? "Rename Tailnet" : "Add Tailnet";

  async function submit(values: { name: string; hostname?: string }) {
    const name = values.name.trim();
    if (!name) return setError("Enter a tailnet name.");
    const hostname = values.hostname?.trim();
    const args = current ? ["rename", current, name] : ["add", name];
    if (hostname) args.push("--hostname", hostname);
    if (await run(args, current ? "Tailnet Renamed" : "Tailnet Added")) {
      if (standalone) await popToRoot();
      else pop();
    }
  }

  return (
    <Form
      navigationTitle={title}
      isLoading={pending}
      actions={
        <ActionPanel>
          {pending ? (
            <Action title="Cancel" icon={Icon.XMarkCircle} onAction={cancel} />
          ) : (
            <Action.SubmitForm title={title} onSubmit={submit} />
          )}
        </ActionPanel>
      }
    >
      <Form.TextField
        id="name"
        title="Local Name"
        placeholder="Work"
        defaultValue={current}
        error={error}
        onChange={() => setError(undefined)}
      />
      {!current && (
        <>
          <Form.TextField
            id="hostname"
            title="Device Name"
            placeholder="Use this Mac’s hostname"
          />
          <Form.Description
            text={
              pending
                ? "Complete sign-in in your browser or cancel here."
                : "Requires a local administrator account. Kestrel opens your browser to sign in."
            }
          />
        </>
      )}
    </Form>
  );
}
