import React, { useEffect, useId, useRef, useState } from "react";
import type { Finished, RunnerState } from "./api";
import { copyText } from "./api";

const cx = (...names: (string | false | undefined)[]) =>
  names.filter(Boolean).join(" ");

// 16px grid, 1.5 stroke, square caps and mitred joins: the geometry of the >_ mark.
const PATHS = {
  play: ["M5 3.5v9l7-4.5z"],
  stop: ["M4 4h8v8H4z"],
  plus: ["M8 3.5v9", "M3.5 8h9"],
  minus: ["M3.5 8h9"],
  search: ["M7 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8z", "M10.2 10.2 13 13"],
  settings: [
    "M2.5 5h5",
    "M11.5 5h2",
    "M9.5 3v4",
    "M2.5 11h2",
    "M8.5 11h5",
    "M6.5 9v4",
  ],
  copy: ["M6 6h7v7H6z", "M10 3H3v7"],
  check: ["M3.5 8.5l3 3 6-7"],
  close: ["M4 4l8 8", "M12 4l-8 8"],
  down: ["M4 6.5l4 4 4-4"],
  right: ["M6.5 4l4 4-4 4"],
  external: ["M9 3h4v4", "M13 3 7.5 8.5", "M11 9.5V13H3V5h3.5"],
  warning: ["M8 2.8 14 13H2z", "M8 6.8v2.4", "M8 11.2v.1"],
  clear: ["M3 4h10", "M3 8h6", "M3 12h4", "M10.5 9.5l3 3", "M13.5 9.5l-3 3"],
  prompt: ["M3 4l4 4-4 4", "M8.5 12H13"],
  list: ["M3 4h10", "M3 8h10", "M3 12h6"],
  question: ["M5.5 6a2.5 2.5 0 1 1 3.6 2.2c-.7.4-1.1.8-1.1 1.6", "M8 12.4v.1"],
};
export type IconName = keyof typeof PATHS;
export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      className="rd-icon"
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="square"
      aria-hidden
    >
      {PATHS[name].map((d) => (
        <path
          key={d}
          d={d}
          fill={name === "play" || name === "stop" ? "currentColor" : "none"}
        />
      ))}
    </svg>
  );
}

type ButtonProps = {
  variant?: "primary" | "secondary" | "quiet" | "danger" | "danger-solid";
  small?: boolean;
  block?: boolean;
  busy?: boolean;
  icon?: IconName;
  /** Shows only the icon. The label becomes its name and tooltip. */
  iconOnly?: string;
} & React.ButtonHTMLAttributes<HTMLButtonElement>;
export function Button({
  variant = "secondary",
  small,
  block,
  busy,
  icon,
  iconOnly,
  children,
  ...rest
}: ButtonProps) {
  return (
    <button
      type="button"
      aria-label={iconOnly}
      title={iconOnly}
      {...rest}
      className={cx(
        "rd-btn",
        `rd-btn-${variant}`,
        !!iconOnly && "rd-btn-only",
        small && "rd-btn-small",
        block && "rd-btn-block",
      )}
      disabled={rest.disabled || busy}
      aria-busy={busy || undefined}
    >
      {busy ? (
        <span className="rd-spin" aria-hidden />
      ) : (
        icon && <Icon name={icon} />
      )}
      {!iconOnly && <span>{children}</span>}
    </button>
  );
}

export function CopyButton({
  text,
  children,
  ...rest
}: { text: string } & ButtonProps) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>();
  useEffect(() => () => clearTimeout(timer.current), []);
  return (
    <Button
      variant="quiet"
      icon={copied ? "check" : "copy"}
      onClick={() => {
        void copyText(text);
        setCopied(true);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => setCopied(false), 1500);
      }}
      {...rest}
    >
      {copied ? "Copied" : children}
    </Button>
  );
}

const WORDS: Record<RunnerState, string> = {
  idle: "Waiting for jobs",
  working: "Running",
  stopped: "Stopped",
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
            className="rd-orbit"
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
      {state === "stopped" && (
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

export function Segmented<T extends string>({
  label,
  options,
  value,
  disabled,
  onChange,
}: {
  label: string;
  options: { value: T; label: string }[];
  value: T;
  disabled?: boolean;
  onChange: (value: T) => void;
}) {
  return (
    <div className="rd-seg" role="group" aria-label={label}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className={cx("rd-seg-opt", option.value === value && "rd-seg-on")}
          aria-pressed={option.value === value}
          disabled={disabled}
          onClick={() => option.value !== value && onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function Switch({
  label,
  hint,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  hint: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  const id = useId();
  return (
    <div className="rd-switch">
      <span className="rd-switch-text">
        <span id={id} className="rd-switch-label">
          {label}
        </span>
        <span id={`${id}n`} className="rd-switch-hint">
          {hint}
        </span>
      </span>
      <button
        type="button"
        role="switch"
        className="rd-switch-track"
        aria-checked={checked}
        aria-labelledby={id}
        aria-describedby={`${id}n`}
        disabled={disabled}
        onClick={() => onChange(!checked)}
      >
        <span className="rd-switch-thumb">
          {checked && <Icon name="check" size={12} />}
        </span>
      </button>
    </div>
  );
}

export function TextField({
  label,
  hideLabel,
  hint,
  error,
  icon,
  iconAfter,
  mono,
  value,
  onChange,
  ...rest
}: {
  label: string;
  hideLabel?: boolean;
  hint?: string;
  error?: string;
  icon?: IconName;
  iconAfter?: IconName;
  mono?: boolean;
  value: string;
  onChange: (value: string) => void;
} & Omit<React.InputHTMLAttributes<HTMLInputElement>, "onChange" | "value">) {
  const id = useId();
  const note = error || hint;
  return (
    <div className={cx("rd-field", !!error && "rd-field-bad")}>
      <label
        htmlFor={id}
        className={cx("rd-field-label", hideLabel && "rd-sr")}
      >
        {label}
      </label>
      <span className="rd-field-box">
        {icon && <Icon name={icon} />}
        <input
          id={id}
          type="text"
          autoComplete="off"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          {...rest}
          className={mono ? "rd-mono" : undefined}
          value={value}
          aria-invalid={!!error || undefined}
          aria-describedby={note ? `${id}n` : undefined}
          onChange={(e) => onChange(e.target.value)}
        />
        {iconAfter && <Icon name={iconAfter} />}
      </span>
      {note && (
        <span id={`${id}n`} className="rd-field-note">
          {error && <Icon name="warning" size={14} />}
          <span>{note}</span>
        </span>
      )}
    </div>
  );
}

export function Chip({
  children,
  disabled,
  onRemove,
}: {
  children: string;
  disabled?: boolean;
  onRemove?: () => void;
}) {
  return (
    <span className={cx("rd-chip", !onRemove && "rd-chip-fixed")}>
      <span className="rd-chip-text">{children}</span>
      {onRemove && (
        <button
          type="button"
          className="rd-chip-x"
          aria-label={`Remove label ${children}`}
          disabled={disabled}
          onClick={onRemove}
        >
          <Icon name="close" size={12} />
        </button>
      )}
    </span>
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

export function Banner({
  tone = "warn",
  title,
  children,
  action,
  onAction,
  onDismiss,
}: {
  tone?: "warn" | "fail";
  title: string;
  children?: React.ReactNode;
  action?: string;
  onAction?: () => void;
  onDismiss?: () => void;
}) {
  return (
    <div
      className={`rd-banner rd-banner-${tone}`}
      role={tone === "fail" ? "alert" : "status"}
    >
      <Icon name="warning" />
      <div className="rd-banner-text">
        <strong>{title}</strong>
        {children && <span>{children}</span>}
      </div>
      {action && (
        <Button small onClick={onAction}>
          {action}
        </Button>
      )}
      {onDismiss && (
        <Button
          small
          variant="quiet"
          icon="close"
          iconOnly="Dismiss"
          onClick={onDismiss}
        />
      )}
    </div>
  );
}

/** Only for decisions that can't be undone. */
export function Dialog({
  title,
  children,
  cancel = "Cancel",
  confirm,
  busy,
  disabled,
  onCancel,
  onConfirm,
}: {
  title: string;
  children: React.ReactNode;
  cancel?: string;
  confirm: string;
  busy: boolean;
  disabled?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const id = useId();
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className="rd-dialog"
      aria-labelledby={id}
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onCancel();
      }}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!busy && !disabled) onConfirm();
        }}
      >
        <h2 id={id} className="rd-dialog-title">
          {title}
        </h2>
        <div className="rd-dialog-body">{children}</div>
        <div className="rd-dialog-foot">
          <Button disabled={busy} onClick={onCancel}>
            {cancel}
          </Button>
          <Button
            type="submit"
            variant="danger-solid"
            disabled={disabled}
            busy={busy}
          >
            {confirm}
          </Button>
        </div>
      </form>
    </dialog>
  );
}
