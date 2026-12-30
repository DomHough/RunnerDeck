import { useVisible } from "./visibility";
import { requestScan, type Report } from "./workflow-scan";
import { WorkflowDetails } from "./workflow-details";
import { match } from "./workflow-match";
import { useSession } from "./session";
import React, { useEffect, useState, useMemo, useCallback } from "react";
import { Button, Chip, Icon, TextField } from "./ui";
import { message, sameLabel, splitLabels, type Requirement } from "./api";

/** What a repository's workflows ask for. Undefined while it isn't available. */
export type Workflows = {
  items?: Requirement[];
  report?: Report;
  loading: boolean;
  error: string;
  retry: () => void;
};
const FRESH = 60_000;

export function useWorkflows(repo: string, signedIn: boolean): Workflows {
  const session = useSession();
  const visible = useVisible();
  const { workflows: cache } = session;
  const [attempt, retry] = useState(0);
  const [result, setResult] = useState<{
    repo: string;
    owner: typeof cache;
    error: string;
  }>();
  const wanted = signedIn ? repo : "";
  useEffect(() => {
    if (!visible || !wanted) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function fetchWorkflows() {
      try {
        await requestScan(session, wanted);
        if (!live) return;
        setResult({ repo: wanted, owner: cache, error: "" });
      } catch (e) {
        if (live) setResult({ repo: wanted, owner: cache, error: message(e) });
      }
      if (live) timer = setTimeout(fetchWorkflows, FRESH);
    }
    const remaining = (cache.get(wanted)?.at ?? 0) + FRESH - Date.now();
    if (remaining > 0) timer = setTimeout(fetchWorkflows, remaining);
    else void fetchWorkflows();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [wanted, attempt, cache, session, visible]);
  const report = cache.get(wanted);
  const items = report?.items;
  const error =
    result?.owner === cache && result.repo === wanted ? result.error : "";
  return {
    items,
    report,
    loading: !!wanted && !items && !error,
    error:
      error && items
        ? "Showing previously loaded workflows. " + error
        : error || report?.warnings.join(" ") || "",
    retry: () => {
      cache.delete(wanted);
      setResult(undefined);
      retry((n) => n + 1);
    },
  };
}

// Labels that describe a kind of machine. Adding one that isn't this machine's would be untrue.
const MACHINE = ["Linux", "Windows", "macOS", "X64", "X86", "ARM", "ARM64"];
export const has = (labels: string[], label: string) =>
  labels.some((other) => sameLabel(other, label));

/** GitHub only sends a job to a runner that has every label it asks for. */
export function check(
  item: Pick<Requirement, "labels" | "known">,
  machine: string[],
  labels: string[],
) {
  const lacks = item.labels.filter(
    (label) => !has(machine, label) && !has(labels, label),
  );
  const wrong = lacks.filter((label) => has(MACHINE, label));
  return {
    has: item.labels.filter((label) => !lacks.includes(label)),
    missing: lacks.filter((label) => !wrong.includes(label)),
    wrong,
    ok: item.known && !lacks.length,
  };
}

/** For labels that describe another kind of machine: `Needs a Linux X64 machine`. */
export function machineWords(wrong: string[]) {
  const kind = MACHINE.filter((name) => has(wrong, name)).join(" ");
  return `Needs ${/^[AX]/.test(kind) ? "an" : "a"} ${kind} machine`;
}

export function canRun(
  items: Requirement[] | undefined,
  machine: string[],
  labels: string[],
) {
  if (!items || !machine.length) return "";
  const matched = new Map<string, boolean | null>();
  for (const item of items) {
    const previous = matched.get(item.file);
    matched.set(
      item.file,
      !item.known || previous === null
        ? null
        : previous !== false && check(item, machine, labels).ok,
    );
  }
  const files = [...matched.values()].filter((v) => v !== null);
  if (!files.length) return "";
  const able = files.filter(Boolean).length;
  return `Can run ${able} of ${files.length} ${files.length === 1 ? "workflow" : "workflows"} that use${files.length === 1 ? "s" : ""} self-hosted runners.`;
}

/** Adds typed or pasted labels, skipping ones the runner has. GitHub ignores case. */
export const withLabels = (have: string[], machine: string[], text: string) =>
  splitLabels(text).reduce(
    (all, label) =>
      has(machine, label) || has(all, label) ? all : [...all, label],
    have,
  );
export function validLabels(text: string) {
  return (
    /^[A-Za-z0-9 ,_.-]*$/.test(text) &&
    splitLabels(text).every((label) => label.length <= 256)
  );
}

export function LabelChips({
  machine,
  labels,
  disabled,
  onRemove,
  children,
}: {
  machine: string[];
  labels: string[];
  disabled: boolean;
  onRemove: (label: string) => void;
  children?: React.ReactNode;
}) {
  return (
    <div className="chips">
      {machine.map((label) => (
        <Chip key={label}>{label}</Chip>
      ))}
      {labels.map((label) => (
        <Chip key={label} disabled={disabled} onRemove={() => onRemove(label)}>
          {label}
        </Chip>
      ))}
      {children}
    </div>
  );
}

const Need = React.memo(function Need({
  item,
  many,
  machine,
  labels,
  disabled,
  onAdd,
}: {
  item: Requirement;
  many: boolean;
  machine: string[];
  labels: string[];
  disabled: boolean;
  onAdd: (label: string) => void;
}) {
  const need = check(item, machine, labels);
  const allowed = match(
    { file: item.file, name: item.name, line: 1, labels: item.labels },
    [...machine, ...labels],
  ).missing;

  const kind = need.wrong.length ? machineWords(need.wrong) : "";
  const state = !item.known
    ? "Can’t tell from the file"
    : need.ok
      ? "Can run here"
      : kind
        ? kind
        : need.missing.length === 1
          ? "Missing a label"
          : `Missing ${need.missing.length} labels`;
  return (
    <li>
      <div className="flow-head">
        <span className="wrap">
          <span className="code">{item.file}</span>
          {many && item.jobs.length > 0 && (
            <span className="small soft"> {item.jobs.join(", ")}</span>
          )}
        </span>
        <span className="flow-state small" data-ok={need.ok}>
          <Icon
            name={need.ok ? "check" : item.known ? "close" : "question"}
            size={14}
          />
          {state}
        </span>
      </div>
      {item.known ? (
        <div className="flow-needs">
          {need.has.map((label) => (
            <span key={label} className="need code-small">
              {label}
            </span>
          ))}
          {need.missing.map((label) =>
            !allowed.includes(label) ? (
              <span className="need code-small" key={label}>
                {label}
              </span>
            ) : (
              <button
                key={label}
                type="button"
                className="label-pick"
                aria-label={`Add label ${label}`}
                disabled={disabled}
                onClick={() => onAdd(label)}
              >
                <Icon name="plus" size={14} />
                <span>{label}</span>
              </button>
            ),
          )}
          {need.wrong.map((label) => (
            <span key={label} className="need need-wrong code-small">
              {label}
            </span>
          ))}
        </div>
      ) : (
        <span className="small soft">
          Its labels are only decided when it runs.
        </span>
      )}
    </li>
  );
});

/** Type a label, take one a workflow needs, or reuse one from another runner. */
export function LabelPicker({
  repo,
  workflows,
  verified = true,
  machine,
  labels,
  others,
  disabled,
  draft,
  onDraft,
  onAdd,
  onRemove,
  onDone,
}: {
  repo: string;
  workflows: Workflows;
  verified?: boolean;
  machine: string[];
  labels: string[];
  /** Labels on the user's other runners. */
  others: string[];
  disabled: boolean;
  draft: string;
  onDraft: (text: string) => void;
  onAdd: (text: string) => void;
  onRemove: (label: string) => void;
  onDone?: () => void;
}) {
  const { items, loading, error, retry, report } = workflows;
  const [proposal, setProposal] = useState<{ label: string; report: Report }>();
  const [trusted, setTrusted] = useState(false);
  const propose = useCallback(
    (label: string) => {
      if (report) {
        setTrusted(false);
        setProposal({ label, report });
      }
    },
    [report],
  );
  const pending =
    verified &&
    proposal &&
    proposal.report === report &&
    !error &&
    !has(labels, proposal.label)
      ? proposal.label
      : "";
  const bad = !validLabels(draft);
  const add = () => {
    if (!disabled && !bad && draft.trim()) onAdd(draft);
  };
  const reuse = others.filter(
    (label) =>
      !has(machine, label) && !items?.some((item) => has(item.labels, label)),
  );
  const counts = useMemo(() => {
    const map = new Map<string, number>();
    for (const item of items ?? [])
      map.set(item.file, (map.get(item.file) ?? 0) + 1);
    return map;
  }, [items]);
  return (
    <div className="label-picker">
      <div className="label-add">
        <TextField
          label="Add a label"
          hideLabel
          mono
          placeholder="Add a label"
          value={draft}
          disabled={disabled}
          error={
            bad
              ? "Use up to 256 letters, numbers, spaces, dots, dashes or underscores per label."
              : undefined
          }
          onChange={onDraft}
          onKeyDown={(e) => {
            const last = labels.at(-1);
            if (
              e.key === "Backspace" &&
              !draft &&
              !onDone &&
              last &&
              !disabled
            ) {
              e.preventDefault();
              onRemove(last);
              return;
            }
            if (e.key !== "Enter") return;
            e.preventDefault();
            add();
          }}
        />
        <Button disabled={disabled || bad || !draft.trim()} onClick={add}>
          Add
        </Button>
        {onDone && (
          <Button variant="quiet" onClick={onDone}>
            Done
          </Button>
        )}
      </div>
      {loading && (
        <p className="small soft" role="status">
          Reading the workflows in {repo}…
        </p>
      )}
      {error && (
        <div className="row gap-2">
          <p className="small soft wrap" role="alert">
            Couldn’t read the workflows in {repo}. {error}
          </p>
          <Button small onClick={retry}>
            Try again
          </Button>
        </div>
      )}
      {report && !error && (
        <Button small variant="quiet" onClick={retry}>
          Refresh workflows
        </Button>
      )}
      {report && !verified && (
        <p className="small soft">
          Showing saved labels until GitHub confirms the current registration.
          Suggestions are paused.
        </p>
      )}
      {report && (
        <WorkflowDetails
          key={repo}
          report={report}
          repo={repo}
          machine={machine}
          labels={labels}
        />
      )}
      {pending && (
        <div className="stack gap-2">
          <strong>Review label · {pending}</strong>
          <span>
            Adding this label can route jobs from {repo} to this machine. Review
            the workflow sources and permissions first.
          </span>
          <label>
            <input
              type="checkbox"
              checked={trusted}
              onChange={(e) => setTrusted(e.target.checked)}
            />{" "}
            I trust these workflows and this machine supports the label.
          </label>
          <div className="row gap-2">
            <Button
              onClick={() => {
                onAdd(pending);
                setProposal(undefined);
              }}
              disabled={!trusted || disabled}
            >
              Confirm label
            </Button>
            <Button onClick={() => setProposal(undefined)}>Cancel</Button>
          </div>
        </div>
      )}
      {!error && items?.length === 0 && (
        <p className="small soft">
          No workflow in {repo} uses self-hosted runners yet.
        </p>
      )}
      {!!items?.length && (
        <div className="stack gap-2">
          <span className="small soft wrap">What workflows in {repo} need</span>
          <ul className="flows">
            {items.map((item, i) => (
              <Need
                key={`${item.file}${i}`}
                item={item}
                many={(counts.get(item.file) ?? 0) > 1}
                machine={machine}
                labels={labels}
                disabled={disabled || !!error || !verified}
                onAdd={propose}
              />
            ))}
          </ul>
        </div>
      )}
      {reuse.length > 0 && (
        <div
          className="stack gap-2"
          role="group"
          aria-label="Labels on your other runners"
        >
          <span className="small soft">Labels on your other runners</span>
          <div className="chips">
            {reuse.map((label) => {
              const on = has(labels, label);
              return (
                <button
                  key={label}
                  type="button"
                  className="label-pick"
                  aria-pressed={on}
                  disabled={disabled}
                  onClick={() => (on ? onRemove(label) : onAdd(label))}
                >
                  <Icon name={on ? "check" : "plus"} size={14} />
                  <span>{label}</span>
                </button>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
