import React, { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import "./style.css";

type Runner = {
  id: string;
  repo: string;
  name: string;
  labels: string;
  path: string;
  service: boolean;
  running: boolean;
  jobs: number;
  registered: boolean;
};
type Snapshot = { root: string; runners: Runner[] };
type Release = {
  version: string;
  url: string;
  prerelease: boolean;
  newer: boolean;
  installable: boolean;
};
type DevicePrompt = {
  user_code: string;
  verification_uri: string;
  expires_in: number;
  interval: number;
};
type DevicePoll =
  | { status: "pending"; interval: number }
  | { status: "connected"; login: string; persistent: boolean }
  | { status: "expired" };
type LogChunk = { source: string; offset: number; data: string };
type Registration = {
  repo: string;
  name: string;
  labels: string;
  service: boolean;
};
const initialForm: Registration = {
  repo: "",
  name: "",
  labels: "",
  service: false,
};
const message = (error: unknown) =>
  typeof error === "string" ? error : String(error);

function RunnerTerminal({ runner }: { runner: Runner }) {
  const terminalRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal>();
  const offsets = useRef<Record<string, number>>({});
  useEffect(() => {
    if (!terminalRef.current) return;
    const term = new Terminal({
      disableStdin: true,
      convertEol: true,
      scrollback: 10000,
      fontFamily: "SF Mono, Menlo, monospace",
      fontSize: 12,
      lineHeight: 1.25,
      theme: {
        background: "#111720",
        foreground: "#c7d2e0",
        cursor: "#70deb3",
        selectionBackground: "#35465c",
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(terminalRef.current);
    fit.fit();
    termRef.current = term;
    offsets.current = {};
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const chunks = await invoke<LogChunk[]>("logs", {
          id: runner.id,
          offsets: offsets.current,
        });
        if (cancelled) return;
        for (const chunk of chunks) {
          offsets.current[chunk.source] = chunk.offset;
          if (chunk.data) term.write(chunk.data);
        }
      } catch (error) {
        if (!cancelled) term.writeln(`\r\nRunnerDeck: ${message(error)}`);
      }
      if (!cancelled) timer = setTimeout(poll, 750);
    };
    poll();
    const resize = new ResizeObserver(() => fit.fit());
    resize.observe(terminalRef.current);
    return () => {
      cancelled = true;
      clearTimeout(timer);
      resize.disconnect();
      term.dispose();
    };
  }, [runner.id]);
  return (
    <section className="terminal-card">
      <div className="terminal-bar">
        <div>
          <span className="terminal-symbol">›_</span> Runner output{" "}
          <span className="muted small">
            {runner.service ? "Service logs" : "Foreground logs"}
          </span>
        </div>
        <button
          className="text-button"
          onClick={() => termRef.current?.clear()}
        >
          Clear display
        </button>
      </div>
      <div className="terminal" ref={terminalRef} />
    </section>
  );
}

function App() {
  const [snapshot, setSnapshot] = useState<Snapshot>({
    root: "~/runners",
    runners: [],
  });
  const [selected, setSelected] = useState("");
  const [username, setUsername] = useState("");
  const [authError, setAuthError] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState("");
  const [modal, setModal] = useState<
    "register" | "settings" | "destroy" | "auth" | "labels" | null
  >(null);
  const [form, setForm] = useState(initialForm);
  const [repositories, setRepositories] = useState<string[] | null>(null);
  const [repoSearch, setRepoSearch] = useState("");
  const [repoError, setRepoError] = useState("");
  const [repoAttempt, setRepoAttempt] = useState(0);
  const [newLabels, setNewLabels] = useState("");
  const [platform, setPlatform] = useState("macos");
  const [clientId, setClientId] = useState("");
  const [configuredId, setConfiguredId] = useState("");
  const [device, setDevice] = useState<DevicePrompt | null>(null);
  const [authBusy, setAuthBusy] = useState(false);
  const openAuth = () => {
    setError("");
    setModal("auth");
  };
  const serviceName =
    platform === "windows"
      ? "Windows service"
      : platform === "linux"
        ? "systemd service"
        : "macOS service";
  const closeModal = () => {
    if (modal === "auth") {
      setDevice(null);
      invoke("cancel_sign_in").catch(() => {});
    }
    setModal(null);
  };
  const [confirmName, setConfirmName] = useState("");
  const [filter, setFilter] = useState("");
  const [dev, setDev] = useState(false);
  const [version, setVersion] = useState("");
  const [release, setRelease] = useState<Release | null>();
  const [installing, setInstalling] = useState("");
  const [checking, setChecking] = useState(false);
  const runner = snapshot.runners.find((r) => r.id === selected);
  const matchingRepos = repositories?.filter((repo) =>
    repo.toLowerCase().includes(repoSearch.trim().toLowerCase()),
  );
  const openRegister = () => {
    if (!username) {
      openAuth();
      return;
    }
    setError("");
    setForm({ ...initialForm, repo: runner?.repo ?? "" });
    setRepoSearch("");
    setRepositories(null);
    setRepoError("");
    setModal("register");
  };
  useEffect(() => {
    if (modal !== "register") return;
    let active = true;
    setRepositories(null);
    setRepoError("");
    invoke<string[]>("list_repositories")
      .then((repos) => {
        if (!active) return;
        setRepositories(repos);
        setForm((previous) => ({
          ...previous,
          repo:
            repos.find(
              (repo) => repo.toLowerCase() === previous.repo.toLowerCase(),
            ) ?? "",
        }));
      })
      .catch((e) => {
        if (active) setRepoError(message(e));
      });
    return () => {
      active = false;
    };
  }, [modal, repoAttempt]);
  const refresh = async () => {
    const result = await invoke<Snapshot>("snapshot");
    setSnapshot(result);
    setSelected((old) =>
      result.runners.some((r) => r.id === old)
        ? old
        : (result.runners[0]?.id ?? ""),
    );
  };
  const checkAuth = async () => {
    try {
      setUsername(await invoke<string>("auth_status"));
      setAuthError("");
    } catch (e) {
      setUsername("");
      setAuthError(message(e));
    }
  };
  const installUpdate = async (version: string) => {
    setError("");
    setInstalling("Preparing update…");
    try {
      const progress = new Channel<string>();
      progress.onmessage = setInstalling;
      await invoke("install_update", { version, progress });
    } catch (e) {
      setInstalling("");
      setError(message(e));
    }
  };
  const checkRelease = async (channel = dev) => {
    setError("");
    setChecking(true);
    setRelease(undefined);
    try {
      setRelease(
        await invoke<Release | null>("update_status", { dev: channel }),
      );
    } catch (e) {
      setError(message(e));
    } finally {
      setChecking(false);
    }
  };
  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        if (live) await refresh();
      } catch (e) {
        if (live) setError(message(e));
      }
      if (live) timer = setTimeout(poll, 2000);
    };
    poll();
    checkAuth();
    invoke<string>("app_version").then(setVersion);
    invoke<string>("platform_name").then(setPlatform);
    invoke<string>("oauth_client_id").then((id) => {
      setConfiguredId(id);
      setClientId(id);
    });
    invoke<{ dev_releases: boolean }>("get_settings")
      .then((s) => setDev(s.dev_releases))
      .catch((e) => setError(message(e)));
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, []);
  useEffect(() => {
    if (!device || modal !== "auth") return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const status = await invoke<DevicePoll>("poll_sign_in");
        if (!active) return;
        if (status.status === "connected") {
          setUsername(status.login);
          setAuthError("");
          setDevice(null);
          setModal(null);
          if (!status.persistent)
            setError(
              "GitHub is connected for this session. The system credential store is unavailable, so sign in again after restarting RunnerDeck.",
            );
        } else if (status.status === "expired") {
          setDevice(null);
          setError(
            "The GitHub authorization expired or was declined. Start again to get a new code.",
          );
        } else timer = setTimeout(poll, status.interval * 1000);
      } catch (e) {
        if (active) {
          setError(message(e));
          setDevice(null);
        }
      }
    };
    timer = setTimeout(poll, device.interval * 1000);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [device, modal]);
  const startAuth = async () => {
    setError("");
    setAuthBusy(true);
    try {
      const next = await invoke<DevicePrompt>("begin_sign_in", { clientId });
      setDevice(next);
    } catch (e) {
      setError(message(e));
    } finally {
      setAuthBusy(false);
    }
  };
  const signOut = async () => {
    try {
      await invoke("sign_out");
      setUsername("");
      setAuthError("Sign in to manage GitHub runners");
      setRelease(undefined);
    } catch (e) {
      setError(message(e));
    }
  };
  const grouped = new Map<string, Runner[]>();
  for (const r of snapshot.runners.filter((r) =>
    `${r.repo}/${r.name}`.toLowerCase().includes(filter.toLowerCase()),
  ))
    grouped.set(r.repo, [...(grouped.get(r.repo) ?? []), r]);
  const perform = async (action: string) => {
    if (!runner || busy) return;
    setError("");
    setBusy(action);
    try {
      await invoke("runner_action", { id: runner.id, action });
      await refresh();
      setModal(null);
    } catch (e) {
      setError(message(e));
      await refresh().catch(() => {});
    } finally {
      setBusy("");
    }
  };
  const register = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!form.repo || !repositories || busy) return;
    setBusy("register");
    setError("");
    try {
      const registered = await invoke<Runner>("register_runner", {
        input: form,
      });
      await refresh();
      setSelected(registered.id);
      setModal(null);
      setForm(initialForm);
    } catch (e) {
      setError(message(e));
      await refresh().catch(() => {});
    } finally {
      setBusy("");
    }
  };
  const addLabels = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!runner || busy) return;
    setError("");
    setBusy("labels");
    try {
      await invoke("add_runner_labels", { id: runner.id, labels: newLabels });
      await refresh();
      setModal(null);
      setNewLabels("");
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy("");
    }
  };
  const changeChannel = async (next: boolean) => {
    try {
      await invoke("set_settings", { devReleases: next });
      setDev(next);
      setRelease(undefined);
    } catch (e) {
      setError(message(e));
    }
  };
  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <span className="logo">›_</span>
          <span>
            Runner<span className="brand-accent">Deck</span>
          </span>
        </div>
        <div className="top-actions">
          <span className="account">
            <i className={`dot ${username ? "online" : ""}`} />
            {username || "GitHub not connected"}
          </span>
          <button
            className="button secondary"
            onClick={() => {
              setModal("settings");
              setRelease(undefined);
            }}
          >
            Settings
          </button>
          <button
            className="button primary"
            onClick={openRegister}
            disabled={!!busy}
          >
            ＋ Register runner
          </button>
        </div>
      </header>
      <div className="workspace">
        <aside className="sidebar">
          <div className="sidebar-heading">
            <div>
              <h2>Repositories</h2>
              <span className="muted small">
                {snapshot.runners.length} runners across{" "}
                {new Set(snapshot.runners.map((r) => r.repo)).size} repositories
              </span>
            </div>
          </div>
          <div className="filter">
            <span>⌕</span>
            <input
              aria-label="Filter repositories and runners"
              placeholder="Filter runners…"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
            />
          </div>
          <nav className="repos">
            {[...grouped].map(([repo, runners]) => (
              <div className="repo-group" key={repo}>
                <div className="repo-name">
                  <span>▱</span>
                  <span title={repo}>{repo}</span>
                  <span className="count">{runners.length}</span>
                </div>
                {runners.map((r) => (
                  <button
                    key={r.id}
                    className={`runner-row ${selected === r.id ? "active" : ""}`}
                    onClick={() => setSelected(r.id)}
                  >
                    <i className={`dot ${r.running ? "online" : ""}`} />
                    <span>
                      {r.name}
                      <small>{r.service ? "Service" : "Foreground"}</small>
                    </span>
                    <span className="row-jobs">{r.jobs}</span>
                  </button>
                ))}
              </div>
            ))}
            {grouped.size === 0 && (
              <div className="side-empty">
                {snapshot.runners.length
                  ? "No matches"
                  : "No runners registered"}
              </div>
            )}
          </nav>
          <footer className="side-footer">
            <span>Runner storage</span>
            <code title={snapshot.root}>{snapshot.root}</code>
          </footer>
        </aside>
        <main className="main">
          <div className="overview">
            <div>
              <span className="eyebrow">RUNNER MANAGEMENT</span>
              <h1>Overview</h1>
            </div>
            <div className="summary">
              <div>
                <strong>{snapshot.runners.length}</strong>
                <span>Registered</span>
              </div>
              <div>
                <strong className="green">
                  {snapshot.runners.filter((r) => r.running).length}
                </strong>
                <span>Running</span>
              </div>
              <div>
                <strong>
                  {snapshot.runners.reduce((sum, r) => sum + r.jobs, 0)}
                </strong>
                <span>Jobs completed</span>
              </div>
            </div>
          </div>
          {error && (
            <div className="error-banner" role="alert">
              <span>{error}</span>
              <button className="text-button" onClick={() => setError("")}>
                Dismiss
              </button>
            </div>
          )}
          {authError && (
            <div className="notice">
              <div>
                <strong>Connect your GitHub account</strong>
                <p>
                  Sign in to register and manage runners for repositories you
                  administer.
                </p>
              </div>
              <button className="button primary" onClick={openAuth}>
                Sign in with GitHub
              </button>
            </div>
          )}
          {runner ? (
            <>
              <section className="detail">
                <div className="detail-title">
                  <div>
                    <div className="breadcrumb">{runner.repo}</div>
                    <h2>{runner.name}</h2>
                  </div>
                  <span className={`status ${runner.running ? "running" : ""}`}>
                    <i className={`dot ${runner.running ? "online" : ""}`} />
                    {runner.running
                      ? "Running"
                      : runner.registered
                        ? "Stopped"
                        : "Unregistered"}
                  </span>
                </div>
                <div className="metrics">
                  <div>
                    <span>Execution mode</span>
                    <strong>
                      {runner.service ? serviceName : "Foreground"}
                    </strong>
                  </div>
                  <div>
                    <span>Completed jobs</span>
                    <strong className="mono">{runner.jobs}</strong>
                  </div>
                  <div>
                    <div className="metric-label-heading">
                      <span>Labels</span>
                      <button
                        className="text-button"
                        disabled={!!busy || !runner.registered}
                        onClick={() => {
                          if (!username) {
                            openAuth();
                            return;
                          }
                          setError("");
                          setNewLabels("");
                          setModal("labels");
                        }}
                      >
                        ＋ Add labels
                      </button>
                    </div>
                    <strong>{runner.labels || "Default"}</strong>
                  </div>
                </div>
                <div className="path" title={runner.path}>
                  <span>⌘</span>
                  <code>{runner.path}</code>
                </div>
                <div className="runner-actions">
                  <button
                    className={`button ${runner.running ? "secondary" : "primary"}`}
                    disabled={!!busy || !runner.registered}
                    onClick={() => perform(runner.running ? "stop" : "start")}
                  >
                    {busy === "start" || busy === "stop"
                      ? "Working…"
                      : runner.running
                        ? "■ Stop runner"
                        : "▶ Start runner"}
                  </button>
                  <button
                    className="button secondary"
                    disabled={!!busy || !runner.registered}
                    onClick={() =>
                      perform(runner.service ? "foreground" : "service")
                    }
                  >
                    {busy === "service" || busy === "foreground"
                      ? "Switching…"
                      : runner.service
                        ? "Switch to foreground"
                        : "Run as service"}
                  </button>
                  <button
                    className="button danger"
                    disabled={!!busy}
                    onClick={() => {
                      setConfirmName("");
                      setModal("destroy");
                    }}
                  >
                    Destroy
                  </button>
                </div>
              </section>
              <RunnerTerminal runner={runner} />
            </>
          ) : (
            <section className="empty-state">
              <div className="empty-icon">›_</div>
              <h2>Register your first runner</h2>
              <p>
                Connect a repository, install a self-hosted runner, and view its
                output directly in RunnerDeck.
              </p>
              <button
                className="button primary"
                onClick={openRegister}
                disabled={!!busy}
              >
                ＋ Register runner
              </button>
            </section>
          )}
        </main>
      </div>
      {modal && (
        <div
          className="modal-overlay"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget && !busy && !authBusy && !installing)
              closeModal();
          }}
        >
          <div className="modal" role="dialog" aria-modal="true">
            <div className="modal-heading">
              <h2>
                {modal === "register"
                  ? "Register runner"
                  : modal === "settings"
                    ? "Settings"
                    : modal === "auth"
                      ? "Sign in to GitHub"
                      : modal === "labels"
                        ? "Add runner labels"
                        : "Destroy runner"}
              </h2>
              <button
                aria-label="Close dialog"
                className="text-button"
                disabled={!!busy || authBusy || !!installing}
                onClick={closeModal}
              >
                ✕
              </button>
            </div>
            {error && (
              <div className="error-banner">
                <span>{error}</span>
              </div>
            )}
            {modal === "auth" && (
              <div>
                {device ? (
                  <>
                    <p>
                      Open GitHub and enter the code below to authorize
                      RunnerDeck.
                    </p>
                    <div
                      className="device-code"
                      aria-label="GitHub device code"
                    >
                      {device.user_code}
                    </div>
                    <button
                      className="button primary"
                      onClick={() =>
                        invoke("open_device_login").catch((e) =>
                          setError(message(e)),
                        )
                      }
                    >
                      Open GitHub
                    </button>
                    <p className="muted small" style={{ marginTop: 12 }}>
                      Waiting for GitHub authorization…
                    </p>
                    <button className="button secondary" onClick={closeModal}>
                      Cancel
                    </button>
                  </>
                ) : (
                  <>
                    <p>
                      Authorize RunnerDeck in your browser to manage self-hosted
                      runners and access releases.
                    </p>
                    {!configuredId && (
                      <label>
                        GitHub OAuth Client ID
                        <input
                          value={clientId}
                          onChange={(e) => setClientId(e.target.value)}
                          placeholder="Public OAuth Client ID"
                        />
                        <span className="muted small">
                          Use an OAuth app with Device Flow enabled.
                        </span>
                      </label>
                    )}
                    <button
                      className="button primary"
                      disabled={authBusy || !clientId}
                      onClick={startAuth}
                    >
                      {authBusy ? "Requesting code…" : "Continue with GitHub"}
                    </button>
                  </>
                )}
              </div>
            )}
            {modal === "register" && (
              <form onSubmit={register}>
                <label>
                  GitHub repository
                  <input
                    type="search"
                    placeholder="Search repositories…"
                    value={repoSearch}
                    disabled={!!busy}
                    onChange={(e) => setRepoSearch(e.target.value)}
                  />
                </label>
                <div
                  className="repo-picker"
                  role="group"
                  aria-label="Available repositories"
                >
                  {repoError ? (
                    <div className="repo-picker-message">
                      <span role="alert">{repoError}</span>
                      <button
                        type="button"
                        className="button secondary"
                        onClick={() => setRepoAttempt((old) => old + 1)}
                      >
                        Retry
                      </button>
                    </div>
                  ) : matchingRepos === undefined ? (
                    <div className="repo-picker-message" role="status">
                      Loading repositories…
                    </div>
                  ) : matchingRepos.length === 0 ? (
                    <div className="repo-picker-message" role="status">
                      {repositories?.length
                        ? "No matching repositories"
                        : "No repositories with administrator access found"}
                    </div>
                  ) : (
                    matchingRepos.map((repo) => (
                      <button
                        key={repo}
                        type="button"
                        className={`repo-option ${form.repo === repo ? "active" : ""}`}
                        aria-pressed={form.repo === repo}
                        disabled={!!busy}
                        onClick={() =>
                          setForm((previous) => ({ ...previous, repo }))
                        }
                      >
                        <span>{repo}</span>
                        {form.repo === repo && <span aria-hidden="true">✓</span>}
                      </button>
                    ))
                  )}
                </div>
                <div className="repo-selection small" aria-live="polite">
                  {repositories && form.repo ? (
                    <span>Selected <strong>{form.repo}</strong></span>
                  ) : (
                    "Select a repository to register a runner."
                  )}
                </div>
                <label>
                  Runner name
                  <input
                    required
                    placeholder="mac-runner-01"
                    value={form.name}
                    onChange={(e) => setForm({ ...form, name: e.target.value })}
                  />
                </label>
                <label>
                  Additional labels <span className="muted">(optional)</span>
                  <input
                    placeholder="build, arm64"
                    value={form.labels}
                    onChange={(e) =>
                      setForm({ ...form, labels: e.target.value })
                    }
                  />
                </label>
                <label className="toggle-row">
                  <span>
                    <strong>Install as service</strong>
                    <small>
                      {platform === "windows"
                        ? "Use Windows Services (administrator required)."
                        : platform === "linux"
                          ? "Use a systemd user service at login."
                          : "Use a macOS LaunchAgent to run at login."}
                    </small>
                  </span>
                  <input
                    type="checkbox"
                    checked={form.service}
                    onChange={(e) =>
                      setForm({ ...form, service: e.target.checked })
                    }
                  />
                </label>
                <p className="muted small">
                  The official runner binary is downloaded and registered using
                  your connected GitHub account.
                </p>
                <div className="modal-actions">
                  <button
                    type="button"
                    className="button secondary"
                    disabled={!!busy}
                    onClick={() => setModal(null)}
                  >
                    Cancel
                  </button>
                  <button
                    className="button primary"
                    disabled={!!busy || !repositories || !form.repo}
                  >
                    {busy === "register"
                      ? "Installing runner…"
                      : "Register runner"}
                  </button>
                </div>
              </form>
            )}
            {modal === "labels" && runner && (
              <form onSubmit={addLabels}>
                <p className="muted small">
                  {runner.repo} / {runner.name}
                </p>
                <label>
                  Additional labels
                  <input
                    required
                    autoFocus
                    placeholder="build, gpu"
                    value={newLabels}
                    disabled={!!busy}
                    onChange={(e) => setNewLabels(e.target.value)}
                  />
                </label>
                <p className="muted small">
                  Separate multiple labels with commas. Labels are added to the
                  existing GitHub registration.
                </p>
                <div className="modal-actions">
                  <button
                    type="button"
                    className="button secondary"
                    disabled={!!busy}
                    onClick={closeModal}
                  >
                    Cancel
                  </button>
                  <button
                    className="button primary"
                    disabled={
                      !!busy || !newLabels.split(",").some((label) => label.trim())
                    }
                  >
                    {busy === "labels" ? "Adding labels…" : "Add labels"}
                  </button>
                </div>
              </form>
            )}
            {modal === "settings" && (
              <div>
                <div className="settings-line">
                  <span>Installed version</span>
                  <strong>v{version || "…"}</strong>
                </div>
                <div className="settings-line">
                  <span>GitHub account</span>
                  <strong>{username || "Disconnected"}</strong>
                </div>
                <button
                  className="button secondary"
                  disabled={!!installing || checking}
                  onClick={username ? signOut : openAuth}
                >
                  {username ? "Sign out" : "Sign in with GitHub"}
                </button>
                <label className="toggle-row">
                  <span>
                    <strong>Developer releases</strong>
                    <small>Include pre-release builds in update checks.</small>
                  </span>
                  <input
                    type="checkbox"
                    disabled={!!installing || checking}
                    checked={dev}
                    onChange={(e) => changeChannel(e.target.checked)}
                  />
                </label>
                <button
                  className="button secondary"
                  onClick={() => checkRelease()}
                  disabled={checking || !!installing}
                >
                  {checking ? "Checking…" : "Check for updates"}
                </button>
                {release === null && (
                  <p className="muted">
                    No releases available for this channel yet.
                  </p>
                )}
                {release && (
                  <div className="release">
                    <strong>
                      {release.newer ? "Update available" : "Latest release"} ·
                      v{release.version}
                    </strong>
                    <span className="muted">
                      {release.prerelease ? "Developer build" : "Production"}
                    </span>
                    {release.newer && release.installable && (
                      <button
                        className="button primary"
                        disabled={!!installing}
                        onClick={() => installUpdate(release.version)}
                      >
                        <span aria-live="polite">{installing || "Update and restart"}</span>
                      </button>
                    )}
                    {release.newer && !release.installable && (
                      <small>This update requires a manual download.</small>
                    )}
                    <button
                      className="button secondary"
                      disabled={!!installing}
                      onClick={() =>
                        invoke("open_release", { url: release.url }).catch(
                          (e) => setError(message(e)),
                        )
                      }
                    >
                      {release.installable ? "View release" : "Open download"}
                    </button>
                  </div>
                )}
              </div>
            )}
            {modal === "destroy" && runner && (
              <>
                <p>
                  Remove <strong>{runner.name}</strong> from GitHub and
                  permanently delete its local runner installation, workspaces
                  and foreground logs. Operating system service logs may be
                  retained.
                </p>
                <label>
                  Type the runner name to confirm
                  <input
                    value={confirmName}
                    onChange={(e) => setConfirmName(e.target.value)}
                    placeholder={runner.name}
                  />
                </label>
                <div className="modal-actions">
                  <button
                    className="button secondary"
                    disabled={!!busy}
                    onClick={() => setModal(null)}
                  >
                    Cancel
                  </button>
                  <button
                    className="button danger filled"
                    disabled={!!busy || confirmName !== runner.name}
                    onClick={() => perform("destroy")}
                  >
                    {busy ? "Removing…" : "Destroy runner"}
                  </button>
                </div>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<App />);
