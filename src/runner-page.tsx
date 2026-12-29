import { Storage } from "./storage";
import { useState } from "react";
import {
  labelsOf,
  startHint,
  stateOf,
  type Platform,
  type Runner,
} from "./api";
import { Activity } from "./activity";
import { Console } from "./runner-output";
import { canRun, LabelChips, LabelPicker, useWorkflows } from "./labels";
import { MODES } from "./new-runner";
import type { Theme } from "./theme";
import { Banner, Button, CopyButton, JobTape, Segmented, Status } from "./ui";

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
  onToggle: () => void;
  onMode: (service: boolean) => void;
  onRemove: () => void;
  onDuplicate: () => void;
  onAddLabel: (text: string) => Promise<boolean>;
  onRemoveLabel: (label: string) => void;
  onSignIn: () => void;
  onError: (error: string) => void;
}) {
  const [storage, setStorage] = useState("");
  const [adding, setAdding] = useState(false);
  const [draft, setDraft] = useState("");
  const state = stateOf(runner);
  const labels = labelsOf(runner);
  const workflows = useWorkflows(
    runner.registered ? runner.repo : "",
    signedIn,
  );
  const able = canRun(workflows.items, machine, labels);
  return (
    <main className="page page-runner scroll">
      {notice}
      <header className="runner-head">
        <div className="stack gap-2">
          <h1 className="runner-title wrap">{runner.name}</h1>
          <div className="row" style={{ gap: "4px 16px" }}>
            <Status state={state} job={runner.current_job} />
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
              blocked={busy || !signedIn || !!runner.current_job}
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
          {state === "stopped" && (
            <Button
              variant="primary"
              icon="play"
              busy={action === "start"}
              disabled={busy}
              onClick={onToggle}
            >
              Start
            </Button>
          )}
          {runner.running && (
            <Button
              icon="stop"
              busy={action === "stop"}
              disabled={busy}
              onClick={onToggle}
            >
              Stop
            </Button>
          )}
        </div>
      </header>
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
              machine={machine}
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
            {adding && (
              <LabelPicker
                repo={runner.repo}
                workflows={workflows}
                machine={machine}
                labels={labels}
                others={others}
                disabled={busy}
                draft={draft}
                onDraft={setDraft}
                onAdd={async (text) => {
                  if ((await onAddLabel(text)) && text === draft) setDraft("");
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
