import { useSession } from "./session";
import React, { useEffect, useState } from "react";
import { Button, Chip, Icon, TextField } from "./ui";
import {
  invoke,
  message,
  sameLabel,
  splitLabels,
  type Requirement,
} from "./api";

/** What a repository's workflows ask for. Undefined while it isn't available. */
export type Workflows = {
  items?: Requirement[];
  loading: boolean;
  error: string;
  retry: () => void;
};
const FRESH = 60_000;

export function useWorkflows(repo: string, signedIn: boolean): Workflows {
  const { workflows: cache } = useSession();
  const [attempt, retry] = useState(0);
  const [result, setResult] = useState<{
    repo: string;
    owner: typeof cache;
    error: string;
  }>();
  const wanted = signedIn ? repo : "";
  useEffect(() => {
    if (!wanted) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function fetchWorkflows() {
      try {
        const items = await invoke<Requirement[]>("workflow_requirements", {
          repo: wanted,
        });
        if (!live) return;
        cache.set(wanted, { at: Date.now(), items });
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
  }, [wanted, attempt, cache]);
  const items = cache.get(wanted)?.items;
  const error =
    result?.owner === cache && result.repo === wanted ? result.error : "";
  return {
    items,
    loading: !!wanted && !items && !error,
    error:
      error && items ? "Showing previously loaded workflows. " + error : error,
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
  const files = [...new Set(items.map((item) => item.file))].filter((file) =>
    items.every((item) => item.file !== file || item.known),
  );
  if (!files.length) return "";
  const able = files.filter((file) =>
    items.every(
      (item) => item.file !== file || check(item, machine, labels).ok,
    ),
  ).length;
  return `Can run ${able} of ${files.length} ${files.length === 1 ? "workflow" : "workflows"} that use${files.length === 1 ? "s" : ""} self-hosted runners.`;
}

/** Adds typed or pasted labels, skipping ones the runner has. GitHub ignores case. */
export const withLabels = (have: string[], machine: string[], text: string) =>
  splitLabels(text).reduce(
    (all, label) =>
      has(machine, label) || has(all, label) ? all : [...all, label],
    have,
  );
const VALID = /^[A-Za-z0-9 ,_.-]*$/;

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

function Need({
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
          {need.missing.map((label) => (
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
          ))}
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
}

/** Type a label, take one a workflow needs, or reuse one from another runner. */
export function LabelPicker({
  repo,
  workflows,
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
  const { items, loading, error, retry } = workflows;
  const bad = !VALID.test(draft);
  const add = () => {
    if (!disabled && !bad && draft.trim()) onAdd(draft);
  };
  const reuse = others.filter(
    (label) =>
      !has(machine, label) && !items?.some((item) => has(item.labels, label)),
  );
  const count = (file: string) =>
    items?.filter((item) => item.file === file).length ?? 0;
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
              ? "Use letters, numbers, spaces, dots, dashes or underscores."
              : undefined
          }
          onChange={onDraft}
          onKeyDown={(e) => {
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
      {items?.length === 0 && (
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
                many={count(item.file) > 1}
                machine={machine}
                labels={labels}
                disabled={disabled}
                onAdd={onAdd}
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
