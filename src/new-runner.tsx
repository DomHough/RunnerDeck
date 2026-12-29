import { useEffect, useRef, useState } from "react";
import {
  invoke,
  message,
  PLATFORM,
  startHint,
  type Platform,
  type Registration,
  type Runner,
} from "./api";
import { LabelChips, LabelPicker, useWorkflows, withLabels } from "./labels";
import { Button, Segmented, TextField } from "./ui";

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

export function NewRunner({
  platform,
  machine,
  runners,
  root,
  others,
  installing,
  blocked,
  onRegister,
  onCancel,
}: {
  platform: Platform;
  machine: string[];
  runners: Runner[];
  root: string;
  others: string[];
  installing: boolean;
  /** Another change is still running. */
  blocked: boolean;
  onRegister: (input: Registration) => void;
  onCancel: () => void;
}) {
  const [repo, setRepo] = useState("");
  const [typedName, setTypedName] = useState<string>();
  const [labels, setLabels] = useState<string[]>([]);
  const [draft, setDraft] = useState("");
  // A Windows service needs administrator rights, so it isn't the default there.
  const [service, setService] = useState<boolean>();
  const asService = service ?? platform !== "windows";
  const workflows = useWorkflows(repo, true);
  const suggested = nextName(repo, runners);
  const value = typedName ?? suggested;
  const name = value.trim();
  const taken =
    !installing &&
    runners.some(
      (r) =>
        r.repo.toLowerCase() === repo.toLowerCase() &&
        r.name.toLowerCase() === name.toLowerCase(),
    );
  const nameError =
    name && (!/^[\w.-]+$/.test(name) || name === "." || name === "..")
      ? "Use letters, numbers, dots, dashes or underscores."
      : name.length > 64
        ? "Use 64 characters or fewer."
        : taken
          ? "This repository already has a runner with that name."
          : undefined;
  const slash = root.includes("\\") ? "\\" : "/";
  return (
    <main className="page scroll">
      <h1 className="page-title new-title">New runner</h1>
      <div className="new">
        <form
          className="new-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (!repo || !name || nameError || installing || blocked) return;
            const all = withLabels(labels, machine, draft);
            setLabels(all);
            setDraft("");
            onRegister({
              repo,
              name,
              labels: all.join(","),
              service: asService,
            });
          }}
        >
          <RepoField value={repo} disabled={installing} onChange={setRepo} />
          <TextField
            label="Runner name"
            mono
            placeholder={suggested || "Choose a repository first"}
            value={value}
            disabled={installing}
            error={nameError}
            hint="Numbered for you, or type your own. Shown in GitHub and used as the folder name."
            onChange={setTypedName}
          />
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
              busy={installing}
              disabled={blocked || !repo || !name || !!nameError}
            >
              {installing ? "Installing runner" : "Register runner"}
            </Button>
            <Button variant="quiet" disabled={installing} onClick={onCancel}>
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
              It registers the runner with{" "}
              {repo ? (
                <span className="code ink wrap">{repo}</span>
              ) : (
                "the repository you choose"
              )}
              .
            </li>
            <li>
              It installs into{" "}
              <span className="code ink wrap">
                {[root, ...(repo || "…").split("/"), name || "…"].join(slash)}
              </span>
            </li>
          </ol>
        </aside>
      </div>
    </main>
  );
}
