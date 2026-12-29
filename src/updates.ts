import { useEffect, useRef, useState } from "react";
import { Channel } from "@tauri-apps/api/core";
import { invoke, message, type Release } from "./api";

export function useUpdates(open: boolean) {
  const [release, setRelease] = useState<Release | null>();
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState("");
  const [installing, setInstalling] = useState("");
  const [dev, setDevState] = useState<boolean>();
  const [saving, setSaving] = useState(false);
  const sequence = useRef(0);
  const [actionError, setActionError] = useState("");
  const active = !!installing;
  const [attempt, retry] = useState(0);
  useEffect(() => {
    if (!open || saving || active) return;
    const request = ++sequence.current;
    setChecking(true);
    setError("");
    setRelease(undefined);
    const check = async () => {
      if (dev === undefined) {
        const settings = await invoke<{ dev_releases: boolean }>(
          "get_settings",
        );
        if (request === sequence.current) setDevState(settings.dev_releases);
        return;
      }
      const result = await invoke<Release | null>("update_status", { dev });
      if (request === sequence.current) setRelease(result);
    };
    void check()
      .catch((e) => {
        if (request === sequence.current) setError(message(e));
      })
      .finally(() => {
        if (request === sequence.current) setChecking(false);
      });
    return () => {
      sequence.current = request + 1;
    };
  }, [open, dev, attempt, saving, active]);
  const install = async (version: string) => {
    setActionError("");
    setError("");
    setInstalling("Preparing update…");
    try {
      const progress = new Channel<string>();
      progress.onmessage = setInstalling;
      await invoke("install_update", { version, progress });
    } catch (e) {
      setInstalling("");
      setActionError(message(e));
    }
  };
  const setDev = async (next: boolean) => {
    sequence.current++;
    setActionError("");
    setSaving(true);
    setRelease(undefined);
    try {
      await invoke("set_settings", { devReleases: next });
      setDevState(next);
    } catch (e) {
      setActionError(message(e));
    } finally {
      setSaving(false);
    }
  };
  return {
    release,
    checking: checking || saving,
    error: actionError || error,
    installing,
    dev: dev ?? false,
    locked: dev === undefined || saving,
    check: () => {
      setActionError("");
      retry((n) => n + 1);
    },
    install,
    setDev,
    view: (url: string) =>
      void invoke("open_release", { url }).catch((e) => setError(message(e))),
  };
}
