import { BuildCache } from "./build-cache";
import { useEffect, useState, useCallback, useRef } from "react";
import { invoke, type Runner } from "./api";
import { Button } from "./ui";

type Policy =
  "retain" | "after_jobs" | { inactive: number } | { limit: number };
type Usage = Record<"builds" | "checkout" | "tools" | "logs" | "other", number>;
function describe(p: Policy) {
  if (p === "retain") return "Keep files";
  if (p === "after_jobs") return "After each job";
  return "inactive" in p
    ? "Idle for " + p.inactive + " h"
    : "Workspace over " + p.limit + " GiB";
}

export function CleanupPolicy({ runner }: { runner?: Runner }) {
  const [defaults, setDefaults] = useState<Policy>();
  const [choice, choose] = useState("inherit");
  const [amount, setAmount] = useState("24");
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState("");
  const expected = runner?.identity ?? null;
  const id = runner?.id ?? null;
  useEffect(() => {
    invoke<[Policy, Policy | null]>("storage_policy", { id, expected })
      .then(([global, override]) => {
        if (!global) return;
        setDefaults(global);
        const current = id ? override : global;
        choose(
          !current
            ? "inherit"
            : typeof current === "string"
              ? current
              : "inactive" in current
                ? "inactive"
                : "limit",
        );
        if (current && typeof current === "object")
          setAmount(String(Object.values(current)[0]));
      })
      .catch((e) => setNotice(String(e)));
  }, [id, expected]);
  const numeric = choice === "inactive" || choice === "limit";
  const save = async () => {
    setSaving(true);
    setNotice("");
    const value =
      choice === "inherit"
        ? null
        : numeric
          ? { [choice]: Number(amount) }
          : choice;
    try {
      await invoke("save_storage_policy", {
        id: runner?.id ?? null,
        expected,
        value,
      });
      setNotice("Policy saved");
    } catch (e) {
      setNotice(String(e));
    } finally {
      setSaving(false);
    }
  };
  return (
    <form
      className="storage-policy"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <strong>
        {runner ? "Automatic cleanup" : "Default workspace cleanup"}
      </strong>
      <p className="soft">
        The completion hook checks job and size policies after workflow steps.
        Without it, cleanup waits for a stopped runner. Inactivity always
        requires a stopped runner and the app open.{" "}
        {runner
          ? "Deletes the entire repository workspace."
          : "Applies to current and future runners without an override. Deletes their repository workspaces."}
      </p>
      <div className="storage-controls">
        <select
          aria-label="Cleanup policy"
          disabled={!defaults || saving}
          value={choice}
          onChange={(e) => {
            choose(e.target.value);
            setNotice("");
            setAmount(e.target.value === "limit" ? "10" : "24");
          }}
        >
          {runner && (
            <option value="inherit">
              Use default · {defaults && describe(defaults)}
            </option>
          )}
          <option value="retain">Keep files</option>
          <option value="after_jobs">After each job</option>
          <option value="inactive">After inactivity</option>
          <option value="limit">Workspace over</option>
        </select>
        {numeric && (
          <label>
            <input
              type="number"
              required
              min={1}
              max={choice === "limit" ? 100000 : 8760}
              disabled={saving}
              value={amount}
              onChange={(e) => {
                setAmount(e.target.value);
                setNotice("");
              }}
            />{" "}
            {choice === "limit" ? "GiB" : "hours"}
          </label>
        )}
        <button
          className="rd-btn rd-btn-secondary"
          disabled={!defaults || saving}
        >
          Save policy
        </button>
      </div>
      {notice && <p role="status">{notice}</p>}
    </form>
  );
}

function CompletionHook({ runner }: { runner: Runner }) {
  const [installed, setInstalled] = useState<boolean>();
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState("");
  const args = { id: runner.id, expected: runner.identity };
  useEffect(() => {
    invoke<boolean>("completion_hook", {
      id: runner.id,
      expected: runner.identity,
      enabled: null,
    })
      .then(setInstalled)
      .catch((e) => setMessage(String(e)));
  }, [runner.id, runner.identity]);
  const toggle = async () => {
    setPending(true);
    try {
      const enabled = await invoke<boolean>("completion_hook", {
        ...args,
        enabled: !installed,
      });
      setInstalled(enabled);
      setMessage(
        "Configuration saved. " +
          (runner.running
            ? "Restart after jobs finish to apply it."
            : "The change applies on the next start."),
      );
    } catch (e) {
      setMessage(String(e));
    } finally {
      setPending(false);
    }
  };
  return (
    <div className="completion-hook">
      <div className="storage-controls">
        <strong>
          Completion hook
          {installed === undefined
            ? ""
            : installed
              ? " · Configured"
              : " · Off"}
        </strong>
        <button
          className="rd-btn rd-btn-secondary"
          disabled={installed === undefined || pending}
          onClick={toggle}
        >
          {pending ? "Saving…" : installed ? "Disable hook" : "Enable hook"}
        </button>
      </div>
      <p className="soft">
        The runner waits for cleanup before accepting another job. Changes apply
        on the next runner start. Keep the RunnerDeck executable in place. The
        app can be closed. With a third-party hook, the open app can still clean
        stopped runners after GitHub confirms they are offline and idle.
      </p>
      {message && <p role="status">{message}</p>}
    </div>
  );
}

function size(bytes: number) {
  const unit = Math.min(4, Math.floor(Math.log2(Math.max(1, bytes)) / 10));
  return (
    (bytes / 1024 ** unit).toFixed(unit ? 1 : 0) +
    " " +
    ["B", "KiB", "MiB", "GiB", "TiB"][unit]
  );
}

export function Storage({
  runner,
  blocked,
  status,
  onClose,
}: {
  runner: Runner;
  blocked: boolean;
  status: string;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const el = ref.current;
    el?.showModal();
    return () => el?.close();
  }, []);
  type Details = {
    present: boolean;
    detached: string[];
    last_attempt: string | null;
  };
  const [details, setDetails] = useState<Details>();
  const [available, setAvailable] = useState<number | null>(null);
  const [usage, setUsage] = useState<Usage>();
  const [scanning, setScanning] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [notice, setNotice] = useState("");
  const args = { id: runner.id, expected: runner.identity };
  const scan = useCallback(async () => {
    setScanning(true);
    setConfirm(false);
    try {
      const { available, present, detached, last_attempt, ...bytes } =
        await invoke<Usage & Details & { available: number | null }>(
          "runner_storage",
          { id: runner.id, expected: runner.identity },
        );
      setAvailable(available);
      setDetails({ present, detached, last_attempt });
      setUsage(bytes);
    } catch (e) {
      setNotice(String(e));
      setUsage(undefined);
    } finally {
      setScanning(false);
    }
  }, [runner.id, runner.identity]);
  useEffect(() => {
    void scan();
  }, [scan]);
  useEffect(() => {
    if (blocked || runner.running) setConfirm(false);
  }, [blocked, runner.running]);
  const clean = async () => {
    setBusy(true);
    setNotice("");
    setConfirm(false);
    try {
      await invoke("clean_workspace", args);
      setNotice("Workspace cleared.");
      await scan();
    } catch (e) {
      setNotice(String(e));
    } finally {
      setBusy(false);
    }
  };
  const total = usage && Object.values(usage).reduce((a, b) => a + b, 0);
  const workspace = usage && usage.checkout + usage.builds;
  const buckets = {
    builds: "Builds & dependencies",
    checkout: "Other workspace files",
    tools: "Tools & actions",
    logs: "Local logs",
    other: "Installation & other files",
  };
  return (
    <dialog
      className="rd-dialog storage scroll"
      ref={ref}
      aria-label="Runner storage"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onClose();
      }}
    >
      <div className="storage-controls">
        <h2 className="rd-dialog-title">Storage · {runner.name}</h2>
        <Button
          variant="quiet"
          icon="close"
          iconOnly="Close storage"
          disabled={busy}
          onClick={onClose}
        />
      </div>
      <span className="code soft">{runner.repo}</span>
      <div className="storage-total">
        <b>{total === undefined ? "Storage" : size(total) + " total"}</b>
        <button
          className="rd-btn rd-btn-quiet"
          disabled={busy || scanning}
          onClick={() => {
            setNotice("");

            void scan();
          }}
        >
          {scanning ? "Measuring…" : "Refresh storage"}
        </button>
      </div>
      {usage && (
        <>
          <div className="storage-bar" aria-hidden="true">
            {Object.entries(usage).map(([key, n]) => (
              <i key={key} className={key} style={{ flexGrow: n }} />
            ))}
          </div>
          <dl>
            {(Object.keys(buckets) as (keyof Usage)[]).map((key) => (
              <div key={key}>
                <dt>
                  <i className={key} />
                  {buckets[key]}
                </dt>
                <dd>{size(usage[key])}</dd>
              </div>
            ))}
          </dl>
          {available != null &&
            (available < 10 * 1024 ** 3 ? (
              <p role="alert" className="missing">
                Low disk space · {size(available)} free on this volume
              </p>
            ) : (
              <p className="soft">{size(available)} free on this volume</p>
            ))}
          <p className="soft">
            Estimated file sizes. Build folders include target, build, dist,
            node_modules, .next and .gradle.
          </p>
        </>
      )}
      <CleanupPolicy runner={runner} />
      <BuildCache key={runner.identity} runner={runner} size={size} />
      <CompletionHook runner={runner} />
      <p className="soft">{status}</p>
      {details?.last_attempt && (
        <p>Last cleanup result · {details.last_attempt}</p>
      )}
      {details?.detached?.map((path) => (
        <p className="wrap" key={path}>
          Files retained for recovery at <code>{path}</code>
        </p>
      ))}
      <strong>Manual cleanup{workspace ? " · " + size(workspace) : ""}</strong>
      <p className="soft">
        Deletes all checkouts, build files and local changes in{" "}
        <code>_work/{runner.repo.split("/")[1]}</code>. Keeps registration,
        tools and runner logs.
      </p>
      {(blocked || runner.running) && (
        <p>
          Wait for jobs to finish, stop the runner and verify offline status
          with GitHub for manual cleanup.
        </p>
      )}
      {notice && <p role="status">{notice}</p>}
      <div className="rd-dialog-foot">
        {confirm && (
          <button
            className="rd-btn rd-btn-secondary"
            onClick={() => setConfirm(false)}
          >
            Cancel
          </button>
        )}
        <button
          className="rd-btn rd-btn-danger"
          disabled={
            runner.running ||
            blocked ||
            busy ||
            scanning ||
            !usage ||
            !details?.present
          }
          onClick={() => (confirm ? void clean() : setConfirm(true))}
        >
          {busy
            ? "Cleaning…"
            : confirm
              ? "Permanently delete workspace"
              : "Clean workspace"}
        </button>
      </div>
    </dialog>
  );
}
