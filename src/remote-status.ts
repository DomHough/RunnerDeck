import { useState, useEffect } from "react";
import { invoke, message, type Runner } from "./api";
import { useVisible } from "./visibility";
import { useSession } from "./session";

type Remote = {
  defaults: string[];
  custom: string;
  busy: boolean;
  status: "online" | "offline";
};
export function useRemoteStatus(runner: Runner, storage: boolean) {
  const visible = useVisible();
  const session = useSession();
  const {
    id,
    identity,
    jobs,
    current_started,
    current_job,
    running,
    registered,
  } = runner;
  const key = JSON.stringify([
    id,
    identity,
    jobs,
    current_started,
    current_job,
    running,
    storage,
    runner.labels,
  ]);
  const enabled = visible && !!session.login && registered && !runner.renewing;
  const [sample, setSample] = useState<{
    key: string;
    session: typeof session;
    at: number;
    remote?: Remote;
    error?: string;
  }>();
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    let expiry: ReturnType<typeof setTimeout>;
    async function read() {
      try {
        const remote = await invoke<Remote>("sync_labels", {
          id,
          expected: identity,
        });
        if (!alive) return;
        if (!remote || typeof remote.busy !== "boolean")
          throw Error("Unknown job status");
        clearTimeout(expiry);
        setSample({ key, session, at: Date.now(), remote });
        expiry = setTimeout(() => setSample(undefined), 45000);
      } catch (e) {
        if (!alive) return;
        clearTimeout(expiry);
        setSample({ key, session, at: Date.now(), error: message(e) });
      }
      timer = setTimeout(read, 30000);
    }
    const focus = () => setRevision((n) => n + 1);
    window.addEventListener("focus", focus);
    setSample(undefined);
    void read();
    return () => {
      alive = false;
      clearTimeout(timer);
      clearTimeout(expiry);
      window.removeEventListener("focus", focus);
    };
  }, [enabled, session, key, id, identity, revision]);
  const current =
    enabled &&
    key === sample?.key &&
    sample.session === session &&
    Date.now() - sample.at < 45000
      ? sample
      : undefined;
  const remote = current?.remote;
  const label = remote
    ? "GitHub " +
      remote.status +
      " · " +
      (remote.busy ? "Job active" : "No active job") +
      " · " +
      new Date(current.at).toLocaleTimeString()
    : current?.error
      ? "GitHub status unknown"
      : "Checking GitHub…";
  return {
    label,
    defaults: remote?.defaults,
    custom: remote?.custom,
    error: current?.error,
    safe: remote?.status === "offline" && remote.busy === false,
    refresh: () => setRevision((n) => n + 1),
  };
}
