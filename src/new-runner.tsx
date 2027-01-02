import { useEffect, useRef, useState } from "react";
import {
  invoke,
  message,
  PLATFORM,
  startHint,
  type Platform,
  type Batch,
} from "./api";
import {
  LabelChips,
  LabelPicker,
  useWorkflows,
  withLabels,
  validLabels,
} from "./labels";
import { Button, Icon, Segmented, TextField } from "./ui";

export const REGISTRATIONS = [
  { value: "once" as const, label: "Keep registration" },
  { value: "ephemeral" as const, label: "Re-register each job" },
];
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
  onChange,
}: {
  value: string;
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
          if (matches?.length === 1) choose(matches[0]!);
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
export type Used = { repo: string; name: string };
const usedIn = (repo: string, used: Used[]) =>
  used
    .filter((r) => r.repo.toLowerCase() === repo.toLowerCase())
    .map((r) => r.name);
function countOn(stem: string, names: string[], from: number) {
  const start = `${stem.toLowerCase()}-`;
  const numbers = names
    .filter((name) => name.toLowerCase().startsWith(start))
    .map((name) => name.slice(start.length))
    .filter((end) => /^\d{1,6}$/.test(end))
    .map(Number);
  return `${stem}-${String(Math.max(from, ...numbers) + 1).padStart(2, "0")}`;
}
export const nextName = (repo: string, used: Used[]) =>
  repo
    ? countOn((split(repo)[1] ?? repo).slice(0, 50), usedIn(repo, used), 0)
    : "";
/** `ios-tests` is taken to be the first, so its copy is `ios-tests-02`. */
export const duplicateName = ({ repo, name }: Used, used: Used[]) =>
  countOn(name.replace(/-?\d{1,6}$/, "") || name, usedIn(repo, used), 1);

const MOST = 10;
/**
 * One runner keeps the name as typed. Several count up from the number it ends in,
 * or from 01, skipping names the repository already uses.
 */
export function copyNames(first: string, count: number, used: string[]) {
  if (!first || count === 1) return first ? [first] : [];
  const [, start = first, digits = ""] = /^(.*?)(\d{0,9})$/.exec(first)!;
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
  if (!last || !names[0]) return "";
  const unbroken = numberOf(last) - numberOf(names[0]) === names.length - 1;
  return names.length > 2 && unbroken
    ? `${names[0]} to ${last}`
    : `${names.slice(0, -1).join(", ")} and ${last}`;
}

function Count({
  value,
  onChange,
}: {
  value: number;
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
      disabled={value + by < 1 || value + by > MOST}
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

/** What the form starts with, when it isn't empty. */
export type Prefill = {
  title: string;
  hint?: string;
  repo: string;
  name?: string;
  count?: number;
  labels?: string[];
  service?: boolean;
  ephemeral?: boolean;
};

export function NewRunner({
  platform,
  machine,
  used,
  root,
  others,
  prefill,
  onRegister,
  onCancel,
}: {
  platform: Platform;
  machine: string[];
  /** Runners on this computer, and those still being set up. */
  used: Used[];
  root: string;
  others: string[];
  prefill?: Prefill;
  onRegister: (batch: Omit<Batch, "id" | "done">) => void;
  onCancel: () => void;
}) {
  const [count, setCount] = useState(prefill?.count ?? 1);
  const [repo, setRepo] = useState(prefill?.repo ?? "");
  const [typedName, setTypedName] = useState(prefill?.name);
  const [labels, setLabels] = useState(prefill?.labels ?? []);
  const [draft, setDraft] = useState("");
  // A Windows service needs administrator rights, so it isn't the default there.
  const [service, setService] = useState(prefill?.service);
  const [ephemeral, setEphemeral] = useState(prefill?.ephemeral ?? false);
  const asService = service ?? platform !== "windows";
  const workflows = useWorkflows(repo, true);
  const suggested = nextName(repo, used);
  const value = typedName ?? suggested;
  const name = value.trim();
  const draftValid = validLabels(draft);
  const inRepo = usedIn(repo, used);
  const names = copyNames(name, count, inRepo);
  const taken =
    count === 1 &&
    inRepo.some((other) => other.toLowerCase() === name.toLowerCase());
  const nameError =
    name && (!/^[\w.-]+$/.test(name) || name === "." || name === "..")
      ? "Use letters, numbers, dots, dashes or underscores."
      : names.some((each) => each.length > 64)
        ? "Use 64 characters or fewer."
        : taken
          ? "This repository already has a runner with that name."
          : undefined;
  const slash = root.includes("\\") ? "\\" : "/";
  return (
    <main className="page scroll">
      <div className="stack gap-1 new-title">
        <h1 className="page-title wrap">{prefill?.title ?? "New runner"}</h1>
        {prefill?.hint && <p className="small soft">{prefill.hint}</p>}
      </div>
      <div className="new">
        <form
          className="new-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (!repo || !name || nameError || !draftValid) return;
            const all = withLabels(labels, machine, draft);
            onRegister({
              repo,
              names,
              labels: all.join(","),
              service: asService,
              ephemeral,
            });
          }}
        >
          <RepoField
            value={repo}
            onChange={(next) => {
              if (repo !== next) {
                setLabels([]);
                setDraft("");
              }
              setRepo(next);
            }}
          />
          <div className="rd-field">
            <div className="name-and-count">
              <TextField
                label={count > 1 ? "First runner’s name" : "Runner name"}
                mono
                placeholder={suggested || "Choose a repository first"}
                value={value}
                error={nameError}
                onChange={setTypedName}
              />
              <Count value={count} onChange={setCount} />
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
                disabled={false}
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
              disabled={false}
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
              onChange={(mode) => setService(mode === "service")}
            />
            <span className="small soft">{startHint(platform, asService)}</span>
          </div>
          <section className="stack gap-2">
            <h2 className="label">After each job</h2>
            <Segmented
              label="After each job"
              options={REGISTRATIONS}
              value={ephemeral ? "ephemeral" : "once"}
              onChange={(value) => setEphemeral(value === "ephemeral")}
            />
            <p className="small soft">
              {ephemeral
                ? "GitHub removes the registration. RunnerDeck needs GitHub admin access to renew it. The workspace and caches are reused, so only run trusted jobs."
                : "A fresh listener reuses the same GitHub runner ID, workspace and caches. Both modes keep runner history and wait while paused."}
            </p>
          </section>
          <div className="row gap-2">
            <Button
              type="submit"
              variant="primary"
              disabled={!repo || !name || !!nameError || !draftValid}
            >
              {count > 1 ? `Register ${count} runners` : "Register runner"}
            </Button>
            <Button variant="quiet" onClick={onCancel}>
              Cancel
            </Button>
          </div>
        </form>
        <aside className="new-steps">
          <h2 className="heading">When you register</h2>
          <ol className="body">
            <li>
              RunnerDeck downloads GitHub’s official runner and verifies its
              checksum.
            </li>
            <li>
              It registers {count > 1 ? `${count} runners` : "the runner"} with{" "}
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
          <p className="small soft">
            This happens in the background. You can carry on using RunnerDeck.
          </p>
        </aside>
      </div>
    </main>
  );
}
