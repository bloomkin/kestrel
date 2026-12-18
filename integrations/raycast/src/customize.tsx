import {
  Action,
  ActionPanel,
  Form,
  Icon,
  useNavigation,
  Keyboard,
} from "@raycast/api";
import { useLocalStorage } from "@raycast/utils";
import { iconOptions } from "./icons";

export type Customization = {
  alias?: string;
  icon?: string;
  pinned?: boolean;
};

export function useCustomizations() {
  const {
    value: customizations = {},
    setValue,
    isLoading,
  } = useLocalStorage<Record<string, Customization>>(
    "device-customizations",
    {},
  );

  async function save(id: string, value: Customization) {
    const next = { ...customizations };
    if (value.alias || value.icon || value.pinned) next[id] = value;
    else delete next[id];
    await setValue(next);
  }

  return { customizations, isLoading, save };
}

type Props = {
  id: string;
  name: string;
  current?: Customization;
  save: (id: string, value: Customization) => Promise<void>;
};

function CustomizeForm({ id, name, current, save }: Props) {
  const { pop } = useNavigation();
  async function submit({ alias, icon }: { alias: string; icon: string }) {
    await save(id, {
      pinned: current?.pinned,
      alias: alias.trim() || undefined,
      icon: icon === "automatic" ? undefined : icon,
    });
    pop();
  }

  return (
    <Form
      navigationTitle={`Customize ${name}`}
      actions={
        <ActionPanel>
          <Action.SubmitForm title="Save Changes" onSubmit={submit} />
        </ActionPanel>
      }
    >
      <Form.TextField
        id="alias"
        title="Alias"
        placeholder={name}
        defaultValue={current?.alias}
        info="Only shown in Raycast. Leave blank to use the device name."
      />
      <Form.Dropdown
        id="icon"
        title="Icon"
        defaultValue={current?.icon ?? "automatic"}
      >
        <Form.Dropdown.Item value="automatic" title="Automatic" />
        {iconOptions.map((option) => (
          <Form.Dropdown.Item key={option.value} {...option} />
        ))}
      </Form.Dropdown>
    </Form>
  );
}

export function CustomizeActions(props: Props) {
  const { id, current, save } = props;
  return (
    <ActionPanel.Section>
      <Action
        title={current?.pinned ? "Unpin Device" : "Pin Device"}
        icon={current?.pinned ? Icon.PinDisabled : Icon.Pin}
        shortcut={{ modifiers: ["cmd", "shift"], key: "p" }}
        onAction={() => save(id, { ...current, pinned: !current?.pinned })}
      />
      <Action.Push
        title="Customize Device…"
        icon={Icon.Pencil}
        shortcut={Keyboard.Shortcut.Common.Edit}
        target={<CustomizeForm {...props} />}
      />
      {(current?.alias || current?.icon) && (
        <Action
          title="Reset Alias and Icon"
          icon={Icon.Undo}
          onAction={() => save(id, { pinned: current.pinned })}
        />
      )}
    </ActionPanel.Section>
  );
}
