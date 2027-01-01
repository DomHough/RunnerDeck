import { Icon, cx } from "./buttons";
import type { RunnerState, Finished } from "../api";
const WORDS: Record<RunnerState, string> = {
  idle: "Waiting for jobs",
  working: "Running",
  stopped: "Stopped",
  disconnected: "Disconnected",
  unregistered: "Setup incomplete",
};
function Glyph({ state }: { state: RunnerState }) {
  return (
    <svg
      className={`rd-glyph rd-glyph-${state}`}
      width={14}
      height={14}
      viewBox="0 0 14 14"
      aria-hidden
    >
      {state === "idle" && <circle cx={7} cy={7} r={4} fill="currentColor" />}
      {state === "working" && (
        <>
          <circle cx={7} cy={7} r={2.5} fill="currentColor" />
          <circle
            cx={7}
            cy={7}
            r={5.75}
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeDasharray="24 12.13"
          />
        </>
      )}
      {state === "unregistered" && (
        <>
          <path d="M7 1.5 13 12.5H1z" fill="currentColor" />
          <path
            d="M7 5.4v3.2M7 10.2v.9"
            stroke="var(--ground)"
            strokeWidth={1.4}
          />
        </>
      )}
      {(state === "stopped" || state === "disconnected") && (
        <circle
          cx={7}
          cy={7}
          r={3.5}
          fill="none"
          stroke="currentColor"
          strokeWidth={1.5}
        />
      )}
    </svg>
  );
}
type StateProps = { state: RunnerState; job: string | null };
const StateWord = ({ state, job }: StateProps) =>
  state === "working" && job ? (
    <>
      Running <span className="rd-status-job">{job}</span>
    </>
  ) : (
    <>{WORDS[state]}</>
  );
export function Status({ state, job }: StateProps) {
  return (
    <span className={`rd-status rd-status-${state}`}>
      <Glyph state={state} />
      <span className="wrap">
        <StateWord state={state} job={job} />
      </span>
    </span>
  );
}

export function RunnerRow({
  name,
  state,
  job,
  selected,
  disabled,
  onSelect,
  onToggle,
}: StateProps & {
  name: string;
  selected: boolean;
  disabled: boolean;
  onSelect: () => void;
  onToggle: () => void;
}) {
  const up = state === "idle" || state === "working";
  return (
    <div className={cx("rd-row", selected && "rd-row-on")}>
      <button
        type="button"
        className="rd-row-main"
        aria-current={selected || undefined}
        onClick={onSelect}
      >
        <Glyph state={state} />
        <span className="rd-row-text">
          <span className="rd-row-name">{name}</span>
          <span className="rd-row-sub">
            <StateWord state={state} job={job} />
          </span>
        </span>
      </button>
      {state !== "unregistered" && (
        <button
          type="button"
          className="rd-row-act"
          aria-label={`${up ? "Stop" : "Start"} ${name}`}
          title={up ? "Stop" : "Start"}
          disabled={disabled}
          onClick={onToggle}
        >
          <Icon name={up ? "stop" : "play"} />
        </button>
      )}
    </div>
  );
}

const PENDING = {
  installing: "Installing",
  waiting: "Waiting to install",
  failed: "Setup failed",
  held: "Not installed",
};
/** A runner that is still being set up. It can't be started or stopped yet. */
export function PendingRow({
  name,
  state,
  selected,
  onSelect,
}: {
  name: string;
  state: keyof typeof PENDING;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <div className={cx("rd-row", selected && "rd-row-on")}>
      <button
        type="button"
        className="rd-row-main"
        aria-current={selected || undefined}
        onClick={onSelect}
      >
        {state === "installing" ? (
          <span className="rd-spin pending-mark" aria-hidden />
        ) : state === "failed" ? (
          <span className="pending-mark step-failed">
            <Icon name="warning" size={14} />
          </span>
        ) : (
          <Glyph state="stopped" />
        )}
        <span className="rd-row-text">
          <span className="rd-row-name">{name}</span>
          <span className="rd-row-sub">{PENDING[state]}</span>
        </span>
      </button>
    </div>
  );
}

export const RESULTS: Record<string, "ok" | "fail" | "cancel"> = {
  Succeeded: "ok",
  SucceededWithIssues: "ok",
  Failed: "fail",
  Abandoned: "fail",
};
/** The latest jobs, oldest first. Failures stand tall, successes stay quiet. */
export function JobTape({ jobs, total }: { jobs: Finished[]; total: number }) {
  if (!jobs.length)
    return (
      <span className="small soft">
        {total ? "Results show here after the next job." : "No jobs yet."}
      </span>
    );
  const cells = jobs.map((job) => RESULTS[job.result] ?? "cancel");
  const failed = cells.filter((cell) => cell === "fail").length;
  return (
    <div className="rd-tape">
      <div
        className="rd-tape-cells"
        role="img"
        aria-label={`Last ${jobs.length} jobs, oldest first. ${failed} failed.`}
      >
        {jobs.map((job, i) => (
          <span
            key={`${job.at}${i}`}
            className={`rd-cell rd-cell-${cells[i]}`}
            title={`${job.name || "Job"}: ${job.result}`}
          />
        ))}
      </div>
      <span className="rd-tape-note">
        {failed ? (
          <>
            <b>{failed} failed</b> of the last {jobs.length}
          </>
        ) : (
          `None failed in the last ${jobs.length}`
        )}
      </span>
    </div>
  );
}
