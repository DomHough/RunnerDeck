import { Storage } from "./storage";
import { useRemoteStatus } from "./remote-status";
import { useState, useMemo } from "react";
import {
  splitLabels,
  startHint,
  stateOf,
  type Platform,
  type Runner,
} from "./api";
import { Activity } from "./activity";
import { Console } from "./runner-output";
import { canRun, LabelChips, LabelPicker, useWorkflows } from "./labels";
import { MODES, REGISTRATIONS } from "./new-runner";
import type { Theme } from "./theme";
import {
  Banner,
  Button,
  Dialog,
  CopyButton,
  JobTape,
  Segmented,
  Status,
} from "./ui";

export function RunnerPage({
  runner,
  platform,
  machine,
  others,
  theme,
  signedIn,
  busy,
  action,
  notice,
  onToggle,
  onMode,
  onRemove,
  onDuplicate,
  onAddLabel,
  onRemoveLabel,
  onSignIn,
  onError,
}: {
  runner: Runner;
  platform: Platform;
  machine: string[];
  others: string[];
  theme: Theme;
  signedIn: boolean;
  /** Something is changing, on this runner or another. */
  busy: boolean;
  /** What is changing on this runner. */
  action: string;
  notice: React.ReactNode;
  onToggle: (action: "start" | "stop" | "ephemeral" | "once") => void;
  onMode: (service: boolean) => void;
  onRemove: () => void;
  onDuplicate: () => void;
  onAddLabel: (text: string) => Promise<boolean>;
  onRemoveLabel: (label: string) => void;
  onSignIn: () => void;
  onError: (error: string) => void;
}) {
  const [changing, setChanging] = useState<string>();
  const [storage, setStorage] = useState("");
  const [adding, setAdding] = useState(false);
  const [draft, setDraft] = useState("");
  const state = stateOf(runner);
  const remote = useRemoteStatus(runner, !!storage);
  const custom = remote.custom ?? runner.labels;
  const labels = useMemo(() => splitLabels(custom), [custom]);
  const defaults = remote.defaults ?? machine;
  const workflows = useWorkflows(
    runner.registered ? runner.repo : "",
    signedIn,
  );
  const able = useMemo(
    () =>
      remote.defaults && !workflows.error
        ? canRun(workflows.items, defaults, labels)
        : "",
    [workflows.items, workflows.error, remote.defaults, defaults, labels],
  );
  return (
    <main className="page page-runner scroll">
      {notice}
      <header className="runner-head">
        <div className="stack gap-2">
          <h1 className="runner-title wrap">{runner.name}</h1>
          <div className="row" style={{ gap: "4px 16px" }}>
            <Status state={state} job={runner.current_job} />
            {signedIn && runner.registered && (
              <span className="small soft" title={remote.error}>
                {remote.label}{" "}
                <Button small variant="quiet" onClick={remote.refresh}>
                  Refresh status
                </Button>
              </span>
            )}
            <span className="runner-path">
              <span className="code soft wrap">{runner.path}</span>
              <CopyButton small iconOnly="Copy path" text={runner.path} />
            </span>
          </div>
        </div>
        <div className="row gap-2">
          {runner.registered && (
            <Button disabled={busy} onClick={() => setStorage(runner.identity)}>
              Storage
            </Button>
          )}
          {storage && storage === runner.identity && (
            <Storage
              key={runner.identity}
              runner={runner}
              blocked={busy || !remote.safe || !!runner.current_job}
              status={
                signedIn ? remote.label : "Sign in to verify GitHub status"
              }
              onClose={() => setStorage("")}
            />
          )}
          <Button variant="danger" disabled={busy} onClick={onRemove}>
            Remove
          </Button>
          {runner.registered && (
            <Button icon="copy" onClick={onDuplicate}>
              Duplicate
            </Button>
          )}
          {(state === "stopped" || state === "disconnected") && (
            <Button
              variant="primary"
              icon="play"
              busy={action === "start"}
              disabled={busy}
              onClick={() => onToggle("start")}
            >
              Start
            </Button>
          )}
          {(runner.running || state === "disconnected") && (
            <Button
              icon="stop"
              busy={action === "stop"}
              disabled={busy}
              onClick={() => onToggle("stop")}
            >
              Stop
            </Button>
          )}
        </div>
      </header>
      {runner.cycle_error && (
        <Banner tone="fail" title="Couldn’t start the next listener">
          {runner.cycle_error} Check GitHub access and choose Start to retry.
        </Banner>
      )}
      {runner.renewing && !runner.cycle_error && (
        <p role="status" className="small soft">
          Between jobs · The next listener will start when enabled and unpaused.
        </p>
      )}
      {runner.running && runner.supervised === false && (
        <p className="small soft">
          Stop and start this runner once to enable single-job listeners.
        </p>
      )}
      {changing === runner.identity && (
        <Dialog
          title="Change how this runner registers?"
          busy={busy}
          danger={false}
          confirm="Save preference"
          onCancel={() => setChanging(undefined)}
          onConfirm={() => {
            setChanging(undefined);
            onToggle(runner.ephemeral ? "once" : "ephemeral");
          }}
        >
          On the next start RunnerDeck will replace this GitHub registration.
          The local history, workspace and caches stay in place.{" "}
          {!runner.ephemeral &&
            "Each job will require a new GitHub registration and ongoing admin access. Only run trusted jobs."}
        </Dialog>
      )}
      {state === "disconnected" && !runner.renewing && (
        <p role="status">
          The service exited. RunnerDeck will retry automatically. Choose Stop
          to prevent retries.
        </p>
      )}
      {state === "unregistered" ? (
        <Banner
          title="This runner was never registered with GitHub"
          action="Remove runner"
          onAction={onRemove}
        >
          Setup stopped partway, so it can’t start. Remove it, then add it
          again.
        </Banner>
      ) : (
        <>
          <div className="row gap-2">
            <span className="small soft">After each job</span>
            {runner.running ? (
              <strong className="small">
                {runner.ephemeral
                  ? "Re-register each job"
                  : "Keep registration"}
              </strong>
            ) : (
              <Segmented
                label="After each job"
                options={REGISTRATIONS}
                value={runner.ephemeral ? "ephemeral" : "once"}
                disabled={busy}
                onChange={(mode) => {
                  if ((mode === "ephemeral") !== !!runner.ephemeral) {
                    if (!signedIn) onSignIn();
                    else setChanging(runner.identity);
                  }
                }}
              />
            )}
          </div>
          <div className="facts">
            <section>
              <h2 className="label">Starts</h2>
              <Segmented
                label="Starts"
                options={MODES}
                value={runner.service ? "service" : "foreground"}
                disabled={busy}
                onChange={(mode) => onMode(mode === "service")}
              />
              <p className="small soft" role="status">
                {action === "service" || action === "foreground"
                  ? "Changing how it starts…"
                  : startHint(platform, runner.service)}
              </p>
            </section>
            <section>
              <h2 className="label">
                <span className="ink">{runner.jobs}</span>{" "}
                {runner.jobs === 1 ? "job" : "jobs"} completed
              </h2>
              <JobTape jobs={runner.recent.slice(-24)} total={runner.jobs} />
            </section>
            <section>
              <h2 className="label">Labels</h2>
              <LabelChips
                machine={defaults}
                labels={labels}
                disabled={busy}
                onRemove={signedIn ? onRemoveLabel : onSignIn}
              >
                {!adding && (
                  <Button
                    variant="quiet"
                    small
                    icon="plus"
                    disabled={busy}
                    onClick={() => (signedIn ? setAdding(true) : onSignIn())}
                  >
                    Add
                  </Button>
                )}
              </LabelChips>
              {able && <p className="small soft">{able}</p>}
              {adding && signedIn && (
                <LabelPicker
                  repo={runner.repo}
                  workflows={workflows}
                  verified={!!remote.defaults}
                  machine={defaults}
                  labels={labels}
                  others={others}
                  disabled={busy}
                  draft={draft}
                  onDraft={setDraft}
                  onAdd={async (text) => {
                    if ((await onAddLabel(text)) && text === draft)
                      setDraft("");
                  }}
                  onRemove={onRemoveLabel}
                  onDone={() => {
                    setAdding(false);
                    setDraft("");
                  }}
                />
              )}
            </section>
          </div>
        </>
      )}
      {runner.registered ? (
        <Activity
          runner={runner}
          theme={theme}
          signedIn={signedIn}
          onSignIn={onSignIn}
          onError={onError}
        />
      ) : (
        <div className="activity">
          <Console runner={runner} theme={theme} />
        </div>
      )}
    </main>
  );
}
