import { useCallback, useEffect, useRef, useState } from "react";
import { invoke, message } from "./api";
import { Button, Dialog, Icon } from "./ui";
import { useVisible } from "./visibility";

type Pause = {
  until: number | null;
  immediate: boolean;
  resuming: boolean;
  targets: {
    id: string;
    stopped: boolean;
    inhibited: boolean;
    error: string | null;
  }[];
};
type Choice = "pause" | "extend" | "force" | "finish";

function Countdown({ until }: { until: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  const seconds = Math.max(0, until - Math.floor(now / 1000));
  return (
    <span className="pause-time">
      {seconds
        ? "Resuming in " +
          Math.floor(seconds / 60) +
          "m " +
          String(seconds % 60).padStart(2, "0") +
          "s"
        : "Resuming…"}
    </span>
  );
}

export function useGlobalPause() {
  const [pause, setPause] = useState<Pause | null>(null);
  const [choice, choose] = useState<Choice>();
  const [duration, setDuration] = useState("30");
  const [custom, setCustom] = useState("");
  const [immediate, setImmediate] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const visible = useVisible();
  const pending = useRef(false);
  const sequence = useRef(0);
  const open = useCallback((action: Choice) => {
    setDuration("30");
    setCustom("");
    setImmediate(action === "force");
    setError("");
    choose(action);
  }, []);
  const run = useCallback(
    async (request?: Choice | "resume", minutes?: number, force = false) => {
      if (pending.current) return;
      const ticket = ++sequence.current;
      if (request) {
        pending.current = true;
        setBusy(true);
        setError("");
      }
      try {
        const result = await invoke<Pause | null>("global_pause", {
          request,
          minutes,
          immediate: force,
        });
        if (ticket !== sequence.current) return;
        setPause(result);
        if (!result)
          choose((current) => (current === "pause" ? current : undefined));
        if (request) choose(undefined);
      } catch (e) {
        if (ticket === sequence.current) setError(message(e));
      } finally {
        if (request) {
          pending.current = false;
          setBusy(false);
        }
      }
    },
    [],
  );
  useEffect(() => {
    if (!visible) return;
    void run();
    const timer = setInterval(() => void run(), 2000);
    return () => clearInterval(timer);
  }, [visible, run]);
  useEffect(() => {
    const show = () => open(pause ? "extend" : "pause");
    const resume = () => void run("resume");
    window.addEventListener("runnerdeck-pause", show);
    window.addEventListener("runnerdeck-resume", resume);
    return () => {
      window.removeEventListener("runnerdeck-pause", show);
      window.removeEventListener("runnerdeck-resume", resume);
    };
  }, [pause, open, run]);
  const waiting =
    pause?.targets.filter((t) => !t.stopped || !t.inhibited).length ?? 0;
  const issues = pause?.targets.filter((t) => t.error) ?? [];
  const minutes =
    duration === "manual"
      ? undefined
      : Number(duration === "custom" ? custom : duration);
  const invalid =
    minutes !== undefined &&
    (!Number.isInteger(minutes) || minutes < 1 || minutes > 4294967295);
  const finishing = choice === "finish";
  const extending = choice === "extend";
  const forceOnly = choice === "force";
  const title = finishing
    ? "Stop retrying failed runners?"
    : extending
      ? pause?.until
        ? "Extend pause"
        : "Set resume timer"
      : forceOnly
        ? "Stop remaining runners?"
        : "Pause all runners";
  return {
    banner: (
      <>
        {pause && (
          <div className="pause-strip">
            <div className="row gap-3">
              <Icon name="pause" />
              <strong>
                {pause.resuming
                  ? "Resuming runners…"
                  : waiting
                    ? "Pausing runners · " + waiting + " pending"
                    : "All runners paused"}
              </strong>
              {pause.resuming &&
                issues.length > 0 &&
                issues.length === pause.targets.length && (
                  <Button small disabled={busy} onClick={() => open("finish")}>
                    Stop retrying
                  </Button>
                )}
              {!pause.resuming && (
                <>
                  {pause.until ? (
                    <Countdown until={pause.until} />
                  ) : (
                    <span>Until you resume</span>
                  )}
                  <span className="pause-spacer" />
                  {!!waiting && !pause.immediate && (
                    <Button small onClick={() => open("force")}>
                      Stop immediately
                    </Button>
                  )}
                  <Button small disabled={busy} onClick={() => open("extend")}>
                    {pause.until ? "Extend pause" : "Set resume timer"}
                  </Button>
                  <Button
                    small
                    disabled={busy}
                    onClick={() => void run("resume")}
                  >
                    Resume now
                  </Button>
                </>
              )}
            </div>
            {!!issues.length && (
              <details>
                <summary>View runner status ({issues.length})</summary>
                {issues.map((t) => (
                  <div key={t.id}>
                    {t.id} · {t.error}
                  </div>
                ))}
              </details>
            )}
          </div>
        )}
        {error && !choice && (
          <div role="alert" className="pause-strip row gap-2">
            {error}
            <Button small onClick={() => setError("")}>
              Dismiss
            </Button>
          </div>
        )}
      </>
    ),
    control: (
      <>
        <Button
          className={pause ? "fleet-button resume" : "fleet-button"}
          icon={pause ? "play" : "pause"}
          disabled={busy || pause?.resuming}
          onClick={() => (pause ? void run("resume") : open("pause"))}
        >
          {pause ? "Resume all runners" : "Pause all runners"}
        </Button>
        {choice && (
          <Dialog
            title={title}
            busy={busy}
            disabled={invalid}
            danger={immediate || finishing}
            confirm={
              finishing
                ? "Stop retrying"
                : immediate
                  ? "Stop immediately"
                  : extending
                    ? title
                    : "Pause runners"
            }
            onCancel={() => {
              choose(undefined);
              setError("");
            }}
            onConfirm={() => void run(choice, minutes, immediate)}
          >
            <div className="stack gap-3">
              {finishing && (
                <p>
                  RunnerDeck will stop trying to restore the remaining runners.
                  You may need to start them and restore their automatic startup
                  settings manually.
                </p>
              )}
              {!forceOnly && !finishing && (
                <>
                  <p>
                    {extending && pause?.until
                      ? "Add time to the existing pause or switch to manual resume."
                      : "Applies to all repositories on this computer. Only runners that were running will restart."}
                  </p>
                  <label className="stack gap-1">
                    {extending && pause?.until ? "Extend by" : "Pause for"}
                    <select
                      value={duration}
                      onChange={(e) => setDuration(e.target.value)}
                    >
                      <option value="15">15 minutes</option>
                      <option value="30">30 minutes</option>
                      <option value="60">1 hour</option>
                      <option value="120">2 hours</option>
                      <option value="custom">Custom duration</option>
                      <option value="manual">Until I resume</option>
                    </select>
                  </label>
                  {duration === "custom" && (
                    <label className="stack gap-1">
                      Minutes
                      <input
                        type="number"
                        min={1}
                        step={1}
                        required
                        value={custom}
                        onChange={(e) => setCustom(e.target.value)}
                      />
                    </label>
                  )}
                </>
              )}
              {choice === "pause" && (
                <label className="row gap-2 ink">
                  <input
                    type="checkbox"
                    checked={immediate}
                    onChange={(e) => setImmediate(e.target.checked)}
                  />
                  Stop immediately
                </label>
              )}
              {immediate ? (
                <p role="alert" className="pause-risk">
                  This can cancel active jobs and lose unfinished work.
                  Interrupted jobs won’t resume automatically.
                </p>
              ) : (
                choice === "pause" && (
                  <p>
                    Single-job listeners finish their current job and stay
                    stopped. Older listeners may take another job until
                    restarted through RunnerDeck.
                  </p>
                )
              )}
              {error && (
                <p role="alert" className="pause-risk">
                  {error}
                </p>
              )}
            </div>
          </Dialog>
        )}
      </>
    ),
  };
}
