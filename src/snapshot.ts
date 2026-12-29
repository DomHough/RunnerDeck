import { useCallback, useEffect, useRef, useState } from "react";
import { invoke, message, type Snapshot } from "./api";

export function useSnapshot(
  signedIn: boolean,
  setError: (error: string) => void,
) {
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [selected, setSelected] = useState("");
  const runners = snapshot?.runners ?? [];
  const runner = runners.find((r) => r.id === selected);
  const latest = useRef(0);
  const refresh = useCallback(async () => {
    const request = ++latest.current;
    const result = await invoke<Snapshot>("snapshot");
    if (request !== latest.current) return;
    setSnapshot(result);
    setSelected((old) =>
      result.runners.some((r) => r.id === old)
        ? old
        : (result.runners[0]?.id ?? ""),
    );
  }, []);
  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    let failed = "";
    const poll = async () => {
      try {
        await refresh();
        failed = "";
      } catch (e) {
        // The same failure every two seconds is one message, not a stream of them.
        const text = message(e);
        if (live && text !== failed) setError(text);
        failed = text;
      }
      if (live) timer = setTimeout(poll, 2000);
    };
    void poll();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [refresh, setError]);
  // Labels can be changed on GitHub too, so look when a runner is opened.
  const selectedId = runner?.registered ? runner.id : "";
  const identity = runner?.identity;
  useEffect(() => {
    if (!selectedId || !signedIn) return;
    invoke("sync_labels", { id: selectedId })
      .then(refresh)
      .catch(() => {});
  }, [selectedId, identity, signedIn, refresh]);

  // Notes where each running job is on GitHub, so history can link to it later.
  const unlinked = runners
    .filter((r) => r.running && r.current_job && !r.current_link)
    .map((r) => r.id)
    .join("\n");
  useEffect(() => {
    if (!unlinked || !signedIn) return;
    const look = () =>
      unlinked
        .split("\n")
        .forEach((id) =>
          invoke("runner_job", { id, running: true }).catch(() => {}),
        );
    const first = setTimeout(look, 3000);
    const again = setInterval(look, 20_000);
    return () => {
      clearTimeout(first);
      clearInterval(again);
    };
  }, [unlinked, signedIn]);

  return { runners, runner, selected, setSelected, snapshot, refresh };
}
