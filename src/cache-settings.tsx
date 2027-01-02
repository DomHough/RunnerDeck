import { useEffect, useRef, useState } from "react";
import { invoke, message, type Runner } from "./api";
import { Button } from "./ui";
import type { Report } from "./build-cache";

export function CompilerTool() {
  const [path, setPath] = useState<string | null>(null);
  const [busy, setBusy] = useState("Checking for sccache…");
  const [error, setError] = useState("");
  async function check(install: boolean) {
    setBusy(
      install ? "Downloading and verifying sccache…" : "Checking for sccache…",
    );
    setError("");
    try {
      setPath(await invoke<string | null>("sccache_tool", { install }));
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy("");
    }
  }
  useEffect(() => {
    void check(false);
  }, []);
  return (
    <div className="stack gap-2 storage-policy">
      <strong>Rust compiler cache (sccache)</strong>
      <div className="setting">
        <span role="status" className="wrap">
          {busy ||
            error ||
            (path ? "Ready to use" : "No compatible installation found")}
        </span>
        {!busy && (
          <Button small onClick={() => void check(!path && !error)}>
            {path || error ? "Check again" : "Install sccache"}
          </Button>
        )}
      </div>
      {path && <span className="code soft wrap">{path}</span>}
      <span className="soft">
        {!path &&
          "RunnerDeck downloads and verifies sccache from GitHub once for this user. "}
        Open a repository and choose Repository settings to share caches across
        its runners.
      </span>
    </div>
  );
}

type Choice = "on" | "off" | "mixed";
function choice(count: number, total: number): Choice {
  return count === total ? "on" : count ? "mixed" : "off";
}

export function RepositorySettings({ runners }: { runners: Runner[] }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [reports, setReports] = useState<Report[]>([]);
  const [deps, setDeps] = useState<Choice>("off");
  const [compiler, setCompiler] = useState<Choice>("off");
  const [limit, setLimit] = useState("10");
  const [busy, setBusy] = useState("");
  const [notice, setNotice] = useState("");
  const first = runners[0];
  if (!first) return null;
  const target = { id: first.id, expected: first.identity };
  const active = runners.filter((r) => r.running || r.current_job);
  const count = runners.length;
  const install = compiler === "on" && !reports[0]?.available;
  const mixed = deps === "mixed" || compiler === "mixed";
  const open = async () => {
    dialog.current?.showModal();
    setReports([]);
    setNotice("");
    setBusy("Checking cache settings…");
    try {
      // Each inspection takes the shared cache lock.
      const data: Report[] = [];
      for (const runner of runners) {
        data.push(
          await invoke<Report>("build_cache", {
            id: runner.id,
            expected: runner.identity,
            request: { action: "inspect" },
          }),
        );
      }
      setDeps(choice(data.filter((r) => r.dependencies).length, count));
      setCompiler(choice(data.filter((r) => r.compiler).length, count));
      setLimit(String(data[0]!.limit));
      setReports(data);
    } catch (e) {
      setNotice(message(e));
    } finally {
      setBusy("");
    }
  };
  const save = async () => {
    if (active.length || mixed || busy || !reports.length) return;
    setBusy(
      install
        ? "Installing sccache and applying settings…"
        : "Applying settings…",
    );
    setNotice("");
    try {
      const result = await invoke<Report>("build_cache", {
        ...target,
        request: {
          action: "save",
          dependencies: deps === "on",
          compiler: compiler === "on",
          limit: compiler === "on" ? Number(limit) : 10,
          repository: Object.fromEntries(
            runners.map((r) => [r.id, r.identity]),
          ),
        },
      });
      setReports(runners.map(() => result));
      setLimit(String(result.limit));
      setNotice(
        `Saved for ${result.configured} ${result.configured === 1 ? "runner" : "runners"}. Changes apply on the next start.`,
      );
    } catch (e) {
      setNotice(message(e));
    } finally {
      setBusy("");
    }
  };
  const option = (
    label: string,
    key: "dependencies" | "compiler",
    value: Choice,
    set: (v: Choice) => void,
  ) => {
    const enabled = reports.filter((r) => r[key]).length;
    return (
      <div className="stack gap-1">
        <div className="storage-controls">
          <label htmlFor={key}>{label}</label>
          <select
            id={key}
            value={value}
            onChange={(e) => {
              set(e.target.value as Choice);
              setNotice("");
            }}
          >
            {enabled > 0 && enabled < count && (
              <option value="mixed">Mixed · choose</option>
            )}
            <option value="on">On for all</option>
            <option value="off">Off for all</option>
          </select>
        </div>
        <span className="soft">
          Enabled on {enabled} of {count}
        </span>
      </div>
    );
  };
  return (
    <>
      <Button onClick={() => void open()}>Repository settings</Button>
      <dialog
        className="rd-dialog storage scroll"
        ref={dialog}
        aria-label="Repository settings"
        onCancel={(e) => {
          if (busy) e.preventDefault();
        }}
      >
        <div className="storage-controls">
          <h2 className="rd-dialog-title">Repository settings</h2>
          <Button
            variant="quiet"
            icon="close"
            iconOnly="Close repository settings"
            disabled={!!busy}
            onClick={() => dialog.current?.close()}
          />
        </div>
        <span className="code soft">
          {first.repo} · {count} local {count === 1 ? "runner" : "runners"}
        </span>
        <div className="storage-policy build-cache">
          <strong>Shared build cache</strong>
          <p className="soft">
            Only share between trusted runners. Jobs can change shared files,
            including Cargo credentials. Checkouts and build outputs stay
            separate.
          </p>
          {reports.length > 0 && (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void save();
              }}
            >
              <fieldset disabled={!!busy}>
                {option(
                  "Cargo home and npm cache",
                  "dependencies",
                  deps,
                  setDeps,
                )}
                {option(
                  "Rust compiler cache (sccache)",
                  "compiler",
                  compiler,
                  setCompiler,
                )}
                {compiler === "on" && (
                  <div className="storage-controls">
                    <label>
                      Compiler limit{" "}
                      <input
                        type="number"
                        min="1"
                        max="100000"
                        required
                        value={limit}
                        onChange={(e) => {
                          setLimit(e.target.value);
                          setNotice("");
                        }}
                      />{" "}
                      GiB
                    </label>
                  </div>
                )}
                {install && (
                  <span className="soft">
                    RunnerDeck will download and verify sccache from GitHub.
                  </span>
                )}
                {active.length > 0 && (
                  <span className="missing">
                    Wait for jobs to finish and stop these runners before
                    applying changes: {active.map((r) => r.name).join(", ")}.
                  </span>
                )}
                <Button
                  type="submit"
                  variant="primary"
                  disabled={!!active.length || mixed}
                >
                  {install
                    ? "Install sccache and apply to all runners"
                    : "Apply to all runners"}
                </Button>
              </fieldset>
            </form>
          )}
        </div>
        {(busy || notice) && <p role="status">{busy || notice}</p>}
      </dialog>
    </>
  );
}
