import { showToast, Toast } from "@raycast/api";
import { showFailureToast } from "@raycast/utils";
import { ChildProcess, execFile } from "node:child_process";
import { accessSync, constants } from "node:fs";
import { isAbsolute, join } from "node:path";
import { promisify } from "node:util";
import { useEffect, useRef, useState } from "react";

const execute = promisify(execFile);

// Raycast does not necessarily inherit the shell's Homebrew PATH.
function executable() {
  const bins = ["/opt/homebrew/bin", "/usr/local/bin"];
  if (process.env.HOMEBREW_PREFIX)
    bins.unshift(join(process.env.HOMEBREW_PREFIX, "bin"));
  for (const dir of [...bins, ...(process.env.PATH ?? "").split(":")]) {
    if (!isAbsolute(dir)) continue;
    const path = join(dir, "kestrel");
    try {
      accessSync(path, constants.X_OK);
      return path;
    } catch {
      continue;
    }
  }
  throw new Error(
    "Install Kestrel with Homebrew and start the kestreld service.",
  );
}

function failure(error: unknown) {
  const stderr = (error as { stderr?: string }).stderr?.trim();
  if (stderr?.includes("Permission denied"))
    return "Kestrel requires a local administrator account.";
  if (stderr?.includes("Cannot connect to kestreld"))
    return "Check that the Kestrel Homebrew service is running as root.";
  return stderr || String(error);
}

export function useSnapshot<T>(command: "status" | "devices") {
  const [snapshot, setSnapshot] = useState<{ data?: T; error?: string }>({});
  useEffect(() => {
    const controller = new AbortController();
    let timer: NodeJS.Timeout | undefined;
    let previous: string | undefined;
    async function read() {
      try {
        const { stdout } = await execute(executable(), [command, "--json"], {
          signal: controller.signal,
          timeout: 6000,
          maxBuffer: 16 * 1024 * 1024,
        });
        if (stdout !== previous) {
          const data: T = JSON.parse(stdout);
          setSnapshot({ data });
          previous = stdout;
        }
      } catch (error) {
        if (controller.signal.aborted) return;
        previous = undefined;
        setSnapshot({ error: failure(error) });
      }
      if (!controller.signal.aborted) timer = setTimeout(read, 2000);
    }
    void read();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [command]);
  return snapshot;
}

export function useTailnetAction() {
  const child = useRef<ChildProcess | undefined>(undefined);
  const [pending, setPending] = useState(false);
  function cancel() {
    child.current?.kill("SIGINT");
  }
  useEffect(() => () => cancel(), []);

  async function run(args: string[], success: string) {
    if (child.current) return false;
    try {
      const command = execute(executable(), args);
      child.current = command.child;
      setPending(true);
      await command;
      await showToast({ style: Toast.Style.Success, title: success });
      return true;
    } catch (error) {
      if ((error as { code?: number }).code === 130) {
        await showToast({ title: "Cancelled" });
      } else {
        await showFailureToast(new Error(failure(error)), {
          title: "Kestrel Command Failed",
        });
      }
      return false;
    } finally {
      child.current = undefined;
      setPending(false);
    }
  }
  return { run, pending, cancel };
}
