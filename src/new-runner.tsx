import { useEffect, useRef, useState } from "react";
import {
  invoke,
  message,
  PLATFORM,
  splitLabels,
  startHint,
  type Platform,
  type Batch,
  type Runner,
} from "./api";
import { LabelChips, LabelPicker, useWorkflows, withLabels } from "./labels";
import { Button, Icon, Segmented, TextField } from "./ui";

export const MODES = [
  { value: "foreground" as const, label: "Manually" },
  { value: "service" as const, label: "Automatically" },
];
const split = (repo: string) => {
  const at = repo.indexOf("/") + 1;
  return [repo.slice(0, at), repo.slice(at)];
};
function RepoName({ repo }: { repo: string }) {
  const [owner, name] = split(repo);
  return (
    <span className="code">
      <span className="soft">{owner}</span>
      {name}
    </span>
  );
}

/** A searchable list until a repository is set, then its name with an X to change it. */
function RepoField({
  value,
  disabled,
  onChange,
}: {
  value: string;
  disabled: boolean;
  onChange: (repo: string) => void;
}) {
  const [repos, setRepos] = useState<string[]>();
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const focusNext = useRef<"input" | "button">();
  useEffect(() => {
    let active = true;
    setRepos(undefined);
    setError("");
    invoke<string[]>("list_repositories")
      .then((all) => active && setRepos(all))
      .catch((e) => active && setError(message(e)));
    return () => {
      active = false;
    };
  }, [attempt]);
  useEffect(() => {
    if (focusNext.current)
      box.current?.querySelector<HTMLElement>(focusNext.current)?.focus();
    focusNext.current = undefined;
  }, [value]);
  const choose = (repo: string) => {
    focusNext.current = repo ? "button" : "input";
    setQuery("");
    setOpen(!repo);
    onChange(repo);
  };
  if (value)
    return (
      <div ref={box} className="stack rd-field">
        <span className="label">Repository</span>
        <div className="repo-set">
          <RepoName repo={value} />
          <Button
            variant="quiet"
            small
            icon="close"
            iconOnly="Change repository"
            disabled={disabled}
            onClick={() => choose("")}
          />
        </div>
      </div>
    );
  const matches = repos?.filter((repo) =>
    repo.toLowerCase().includes(query.trim().toLowerCase()),
  );
  return (
    <div
      ref={box}
      className="repo-find"
      onFocus={() => setOpen(true)}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false);
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") return setOpen(false);
        if (e.key === "Enter" && e.target instanceof HTMLInputElement) {
          e.preventDefault();
          if (matches?.length === 1) choose(matches[0]);
          return;
        }
        if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
        e.preventDefault();
        setOpen(true);
        const stops = Array.from(
          e.currentTarget.querySelectorAll<HTMLElement>("input, button"),
        );
        const at = stops.indexOf(document.activeElement as HTMLElement);
        stops[at + (e.key === "ArrowDown" ? 1 : -1)]?.focus();
      }}
    >
      <TextField
        label="Repository"
        icon="search"
        iconAfter="down"
        type="search"
        placeholder="Choose a repository"
        value={query}
        aria-expanded={open}
        onClick={() => setOpen(true)}
        onChange={(text) => {
          setQuery(text);
          setOpen(true);
        }}
      />
      {open && (
        <div
          className="repo-menu rd-pick"
          role="group"
          aria-label="Repositories you administer"
          onMouseDown={(e) => {
            // Keeps focus in the field, while the list can still be scrolled.
            if (e.target !== e.currentTarget) e.preventDefault();
          }}
        >
          {matches?.map((repo) => (
            <button
              key={repo}
              type="button"
              className="rd-pick-row"
              onClick={() => choose(repo)}
            >
              <RepoName repo={repo} />
            </button>
          ))}
          {error ? (
            <div className="rd-pick-msg stack gap-2">
              <span role="alert">{error}</span>
              <span>
                <Button small onClick={() => setAttempt((old) => old + 1)}>
                  Try again
                </Button>
              </span>
            </div>
          ) : (
            !matches?.length && (
              <p className="rd-pick-msg" role="status">
                {!matches
                  ? "Loading repositories…"
                  : repos?.length
                    ? "No repositories match."
                    : "You need administrator access to a repository to add a runner."}
              </p>
            )
          )}
        </div>
      )}
    </div>
  );
}

/** The next number after the highest one this repository already uses. */
export function nextName(repo: string, runners: Runner[]) {
  if (!repo) return "";
  const stem = split(repo)[1].slice(0, 50);
  const used = runners
    .filter((r) => r.repo.toLowerCase() === repo.toLowerCase())
    .map((r) => r.name)
    .filter((name) => name.toLowerCase().startsWith(`${stem.toLowerCase()}-`))
    .map((name) => name.slice(stem.length + 1))
    .filter((end) => /^\d{1,6}$/.test(end))
    .map(Number);
  return `${stem}-${String(Math.max(0, ...used) + 1).padStart(2, "0")}`;
}

const MOST = 10;
/**
 * One runner keeps the name as typed. Several count up from the number it ends in,
 * or from 01, skipping names the repository already uses.
 */
export function copyNames(first: string, count: number, used: string[]) {
  if (!first || count === 1) return first ? [first] : [];
  const [, start, digits] = /^(.*?)(\d{0,9})$/.exec(first)!;
  const stem = digits || start.endsWith("-") ? start : `${start}-`;
  const taken = new Set(used.map((name) => name.toLowerCase()));
  const names: string[] = [];
  for (let n = digits ? Number(digits) : 1; names.length < count; n++) {
    const name = stem + String(n).padStart(digits.length || 2, "0");
    if (!taken.has(name.toLowerCase())) names.push(name);
  }
  return names;
}
const numberOf = (name: string) => Number(/\d*$/.exec(name)![0]);
function listNames(names: string[]) {
  const last = names[names.length - 1];
  const unbroken = numberOf(last) - numberOf(names[0]) === names.length - 1;
  return names.length > 2 && unbroken
    ? `${names[0]} to ${last}`
    : `${names.slice(0, -1).join(", ")} and ${last}`;
}

function Count({
  value,
  disabled,
  onChange,
}: {
  value: number;
  disabled: boolean;
  onChange: (count: number) => void;
}) {
  // What is being typed, until it is left. It can be empty or too high for a moment.
  const [text, setText] = useState<string>();
  const set = (count: number) => {
    setText(undefined);
    onChange(Math.max(1, Math.min(MOST, count)));
  };
  const step = (by: number, label: string, icon: "plus" | "minus") => (
    <button
      type="button"
      aria-label={label}
      disabled={disabled || value + by < 1 || value + by > MOST}
      onClick={() => set(value + by)}
    >
      <Icon name={icon} />
    </button>
  );
  return (
    <div className="rd-field" role="group" aria-label="How many">
      <span className="rd-field-label">How many</span>
      <div className="count">
        {step(-1, "One fewer", "minus")}
        <input
          type="text"
          inputMode="numeric"
          autoComplete="off"
          aria-label="How many runners"
          value={text ?? String(value)}
          disabled={disabled}
          onChange={(e) => {
            const next = e.target.value.replace(/\D/g, "").slice(0, 2);
            setText(next);
            if (Number(next) >= 1 && Number(next) <= MOST)
              onChange(Number(next));
          }}
          onBlur={() => set(Number(text) || value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              set(Number(text) || value);
            }
            if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
            e.preventDefault();
            set(value + (e.key === "ArrowUp" ? 1 : -1));
          }}
        />
        {step(1, "One more", "plus")}
      </div>
    </div>
  );
}

/** Takes the place of the explanation while several runners are set up. */
function Progress({ batch }: { batch: Batch }) {
  const { names, done, error, service } = batch;
  return (
    <>
      <h2 className="heading">
        {error
          ? `${done} of ${names.length} runners are ready`
          : `Setting up ${names.length} runners`}
      </h2>
      <ul className="steps" aria-live="polite">
        {names.map((name, i) => {
          const failed = i === done && !!error;
          return (
            <li key={name} data-on={i <= done}>
              {i < done ? (
                <Icon name="check" />
              ) : failed ? (
                <span className="step-failed">
                  <Icon name="warning" />
                </span>
              ) : i === done ? (
                <span className="rd-spin" aria-hidden />
              ) : (
                <span aria-hidden />
              )}
              <span className="code wrap">{name}</span>
              <span className="small">
                {i < done
                  ? "Ready"
                  : failed
                    ? "Failed"
                    : i === done
                      ? "Installing"
                      : error
                        ? "Not started"
                        : "Waiting"}
              </span>
              {failed && <span className="small step-why wrap">{error}</span>}
            </li>
          );
        })}
      </ul>
      <p className="small soft">
        {error
          ? "Runners that are ready stay. Trying again carries on with the rest."
          : service
            ? "Each one starts as soon as it is ready."
            : "Start each one when you need it."}
      </p>
    </>
  );
}

export function NewRunner({
  platform,
  machine,
  runners,
  root,
  others,
  batch,
  blocked,
  onRegister,
  onCancel,
  onStop,
}: {
  platform: Platform;
  machine: string[];
  runners: Runner[];
  root: string;
  others: string[];
  /** What this form is setting up. It stays locked until that finishes or is stopped. */
  batch?: Batch;
  /** Another change is still running. */
  blocked: boolean;
  onRegister: (batch: Batch) => void;
  onCancel: () => void;
  /** Keeps the runners that are ready and gives up on the rest. */
  onStop: (batch: Batch) => void;
}) {
  const failed = !!batch?.error;
  const installing = !!batch;
  // Signing in again replaces this page, so a batch under way fills the form back in.
  const [count, setCount] = useState(batch?.names.length ?? 1);
  const [repo, setRepo] = useState(batch?.repo ?? "");
  const [typedName, setTypedName] = useState<string>();
  const [labels, setLabels] = useState(() => splitLabels(batch?.labels ?? ""));
  const [draft, setDraft] = useState("");
  // A Windows service needs administrator rights, so it isn't the default there.
  const [service, setService] = useState(batch?.service);
  const asService = service ?? platform !== "windows";
  const workflows = useWorkflows(repo, true);
  const suggested = nextName(repo, runners);
  const used = runners
    .filter((r) => r.repo.toLowerCase() === repo.toLowerCase())
    .map((r) => r.name);
  // Finished runners would push the suggestion on, so a batch keeps the name it began with.
  const value = batch ? batch.names[0] : (typedName ?? suggested);
  const name = value.trim();
  const names = batch?.names ?? copyNames(name, count, used);
  const taken =
    !batch &&
    count === 1 &&
    used.some((other) => other.toLowerCase() === name.toLowerCase());
  const nameError =
    name && (!/^[\w.-]+$/.test(name) || name === "." || name === "..")
      ? "Use letters, numbers, dots, dashes or underscores."
      : names.some((each) => each.length > 64)
        ? "Use 64 characters or fewer."
        : taken
          ? "This repository already has a runner with that name."
          : undefined;
  // In a narrow window the progress sits below the button that starts it.
  const steps = useRef<HTMLElement>(null);
  const showing = !!batch && count > 1;
  useEffect(() => {
    if (showing) steps.current?.scrollIntoView({ block: "nearest" });
  }, [showing, failed]);
  const slash = root.includes("\\") ? "\\" : "/";
  return (
    <main className="page scroll">
      <h1 className="page-title new-title">New runner</h1>
      <div className="new">
        <form
          className="new-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (batch) return failed ? onRegister(batch) : undefined;
            if (!repo || !name || nameError || blocked) return;
            const all = withLabels(labels, machine, draft);
            setLabels(all);
            setDraft("");
            onRegister({
              repo,
              names,
              done: 0,
              labels: all.join(","),
              service: asService,
            });
          }}
        >
          <RepoField value={repo} disabled={installing} onChange={setRepo} />
          <div className="rd-field">
            <div className="name-and-count">
              <TextField
                label={count > 1 ? "First runner’s name" : "Runner name"}
                mono
                placeholder={suggested || "Choose a repository first"}
                value={value}
                disabled={installing}
                error={nameError}
                onChange={setTypedName}
              />
              <Count value={count} disabled={installing} onChange={setCount} />
            </div>
            <span className="small soft wrap">
              {count === 1 ? (
                "Numbered for you, or type your own. Shown in GitHub and used as the folder name."
              ) : names.length ? (
                <>
                  <span className="code-small ink">{listNames(names)}</span>,
                  with the same labels and start setting. Together they can run{" "}
                  {count} jobs at once.
                </>
              ) : (
                "Copies are numbered from this name, with the same labels and start setting."
              )}
            </span>
          </div>
          <section className="stack gap-3">
            <div className="stack gap-2">
              <h2 className="label">Labels</h2>
              <LabelChips
                machine={machine}
                labels={labels}
                disabled={installing}
                onRemove={(label) =>
                  setLabels(labels.filter((other) => other !== label))
                }
              />
              {machine.length > 0 && (
                <span className="small soft">
                  Every runner on {PLATFORM[platform].computer} gets{" "}
                  {machine.slice(0, -1).join(", ")} and {machine.at(-1)}{" "}
                  automatically.
                </span>
              )}
            </div>
            <LabelPicker
              repo={repo}
              workflows={workflows}
              machine={machine}
              labels={labels}
              others={others}
              disabled={installing}
              draft={draft}
              onDraft={setDraft}
              onAdd={(text) => {
                setLabels(withLabels(labels, machine, text));
                if (text === draft) setDraft("");
              }}
              onRemove={(label) =>
                setLabels(
                  labels.filter(
                    (other) => other.toLowerCase() !== label.toLowerCase(),
                  ),
                )
              }
            />
            {!repo && (
              <p className="small soft">
                Choose a repository to see what its workflows need.
              </p>
            )}
          </section>
          <div className="stack gap-2" style={{ alignItems: "flex-start" }}>
            <h2 className="label">Starts</h2>
            <Segmented
              label="Starts"
              options={MODES}
              value={asService ? "service" : "foreground"}
              disabled={installing}
              onChange={(mode) => setService(mode === "service")}
            />
            <span className="small soft">{startHint(platform, asService)}</span>
          </div>
          <div className="row gap-2">
            <Button
              type="submit"
              variant="primary"
              busy={installing && !failed}
              disabled={blocked || !repo || !name || !!nameError}
            >
              {failed
                ? "Try again"
                : batch && count > 1
                  ? `Installing ${batch.done + 1} of ${count}`
                  : batch
                    ? "Installing runner"
                    : count > 1
                      ? `Register ${count} runners`
                      : "Register runner"}
            </Button>
            <Button
              variant="quiet"
              disabled={installing && !failed}
              onClick={() => (batch ? onStop(batch) : onCancel())}
            >
              {failed ? "Stop here" : "Cancel"}
            </Button>
          </div>
        </form>
        <aside ref={steps} className="new-steps">
          {showing ? (
            <Progress batch={batch} />
          ) : (
            <>
              <h2 className="heading">When you register</h2>
              <ol className="body">
                <li>
                  RunnerDeck downloads GitHub’s official runner and verifies its
                  checksum.
                </li>
                <li>
                  It registers {count > 1 ? `${count} runners` : "the runner"}{" "}
                  with{" "}
                  {repo ? (
                    <span className="code ink wrap">{repo}</span>
                  ) : (
                    "the repository you choose"
                  )}
                  .
                </li>
                <li>
                  {count > 1
                    ? "It installs each one into its own folder in"
                    : "It installs into"}{" "}
                  <span className="code ink wrap">
                    {[
                      root,
                      ...(repo || "…").split("/"),
                      ...(count > 1 ? [] : [name || "…"]),
                    ].join(slash)}
                  </span>
                </li>
              </ol>
            </>
          )}
        </aside>
      </div>
    </main>
  );
}
