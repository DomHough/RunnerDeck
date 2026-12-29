import { useEffect, useRef, useState } from "react";
import { Channel } from "@tauri-apps/api/core";
import icon from "../src-tauri/icons/128x128@2x.png";
import {
  invoke,
  labelsOf,
  message,
  sameLabel,
  stateOf,
  type Batch,
  type Platform,
  type Release,
  type Runner,
  type Snapshot,
} from "./api";
import { NewRunner } from "./new-runner";
import { RunnerPage } from "./runner-page";
import { Settings } from "./settings";
import { SignIn } from "./sign-in";
import { useTheme } from "./theme";
import { Banner, Button, Dialog, RunnerRow, TextField } from "./ui";

type Screen = "runner" | "new" | "settings" | "sign-in";
/** `offline` means GitHub couldn't be reached, which says nothing about being signed in. */
type Auth =
  | { state: "checking" }
  | { state: "in"; login: string }
  | { state: "out"; error?: string }
  | { state: "offline"; error: string };
type Ask =
  | { kind: "stop"; id: string; action: "stop" | "service" | "foreground" }
  | { kind: "remove"; id: string };
const SKIPPED = "skipped-sign-in";
const unreachable = (error: string) =>
  /^GitHub API \((?!401)|sending request|timed out/.test(error);

function useUpdates() {
  const [release, setRelease] = useState<Release | null>();
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState("");
  const [installing, setInstalling] = useState("");
  const [dev, setDevState] = useState(false);
  useEffect(() => {
    invoke<{ dev_releases: boolean }>("get_settings")
      .then((s) => setDevState(s.dev_releases))
      .catch((e) => setError(message(e)));
  }, []);
  const check = async (channel = dev) => {
    setError("");
    setChecking(true);
    try {
      setRelease(
        await invoke<Release | null>("update_status", { dev: channel }),
      );
    } catch (e) {
      setRelease(undefined);
      setError(message(e));
    } finally {
      setChecking(false);
    }
  };
  const install = async (version: string) => {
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
  const setDev = async (next: boolean) => {
    try {
      await invoke("set_settings", { devReleases: next });
      setDevState(next);
      setRelease(undefined);
      await check(next);
    } catch (e) {
      setError(message(e));
    }
  };
  return {
    release,
    checking,
    error,
    installing,
    dev,
    check: () => void check(),
    install: (version: string) => void install(version),
    view: (url: string) =>
      void invoke("open_release", { url }).catch((e) => setError(message(e))),
    setDev: (next: boolean) => void setDev(next),
    forget: () => {
      setRelease(undefined);
      setError("");
    },
  };
}

export function App() {
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [selected, setSelected] = useState("");
  const [screen, setScreen] = useState<Screen>("runner");
  const afterSignIn = useRef<Screen>("runner");
  const [auth, setAuth] = useState<Auth>({ state: "checking" });
  const [error, setError] = useState("");
  const [busy, setBusy] = useState<{ id: string; action: string }>();
  const [batch, setBatch] = useState<Batch>();
  const [ask, setAsk] = useState<Ask>();
  const [typed, setTyped] = useState("");
  const [filter, setFilter] = useState("");
  const [platform, setPlatform] = useState<Platform>("macos");
  const [machine, setMachine] = useState<string[]>([]);
  const [version, setVersion] = useState("");
  const { choice, theme, choose } = useTheme();
  const updates = useUpdates();

  const runners = snapshot?.runners ?? [];
  const runner = runners.find((r) => r.id === selected);
  const signedIn = auth.state === "in";
  const registering = busy?.action === "register";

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
      setAuth({ state: "in", login: await invoke<string>("auth_status") });
    } catch (e) {
      const text = message(e);
      setAuth(
        unreachable(text)
          ? { state: "offline", error: text }
          : {
              state: "out",
              error: /^Sign in to GitHub/.test(text) ? undefined : text,
            },
      );
    }
  };
  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    let failed = "";
    const poll = async () => {
      try {
        await refresh();
        failed = "";
      } catch (e) {
        // The same failure every two seconds is one message, not a stream of them.
        const text = message(e);
        if (live && text !== failed) setError(text);
        failed = text;
      }
      if (live) timer = setTimeout(poll, 2000);
    };
    void poll();
    void checkAuth();
    invoke<string>("app_version")
      .then(setVersion)
      .catch(() => {});
    invoke<Platform>("platform_name")
      .then(setPlatform)
      .catch(() => {});
    invoke<string[]>("machine_labels")
      .then(setMachine)
      .catch(() => {});
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, []);

  const signIn = (then: Screen = "runner") => {
    afterSignIn.current = then;
    setAsk(undefined);
    setScreen("sign-in");
  };
  // The first run opens on Connect GitHub. Later runs, or with runners here, start on them.
  const greeted = useRef(false);
  useEffect(() => {
    if (greeted.current || !snapshot || auth.state === "checking") return;
    greeted.current = true;
    if (
      auth.state === "out" &&
      !snapshot.runners.length &&
      !localStorage.getItem(SKIPPED)
    )
      signIn();
  }, [snapshot, auth]);

  // Labels can be changed on GitHub too, so look when a runner is opened.
  const selectedId = runner?.registered ? runner.id : "";
  useEffect(() => {
    if (!selectedId || !signedIn) return;
    invoke("sync_labels", { id: selectedId })
      .then(refresh)
      .catch(() => {});
  }, [selectedId, signedIn]);

  // Notes where each running job is on GitHub, so history can link to it later.
  const unlinked = runners
    .filter((r) => r.running && r.current_job && !r.current_link)
    .map((r) => r.id)
    .join("\n");
  useEffect(() => {
    if (!unlinked || !signedIn) return;
    const look = () =>
      unlinked
        .split("\n")
        .forEach((id) =>
          invoke("runner_job", { id, running: true }).catch(() => {}),
        );
    const first = setTimeout(look, 3000);
    const again = setInterval(look, 20_000);
    return () => {
      clearTimeout(first);
      clearInterval(again);
    };
  }, [unlinked, signedIn]);

  /** Runs one change at a time and reports whether it worked. */
  const change = async (
    id: string,
    action: string,
    run: () => Promise<unknown>,
  ) => {
    if (busy) return false;
    setError("");
    setBusy({ id, action });
    try {
      await run();
      return true;
    } catch (e) {
      const name = runners.find((r) => r.id === id)?.name;
      setError(name ? `${name}: ${message(e)}` : message(e));
      return false;
    } finally {
      await refresh().catch(() => {});
      setBusy(undefined);
    }
  };
  const act = async (id: string, action: string) => {
    await change(id, action, () => invoke("runner_action", { id, action }));
    setAsk(undefined);
  };
  const open = (id: string) => {
    setSelected(id);
    setScreen("runner");
  };
  const toggle = (r: Runner) => {
    const state = stateOf(r);
    if (state === "working") {
      open(r.id);
      setAsk({ kind: "stop", id: r.id, action: "stop" });
    } else void act(r.id, state === "idle" ? "stop" : "start");
  };
  const setMode = (r: Runner, service: boolean) => {
    const action = service ? "service" : "foreground";
    // Windows registers the runner again to change this, which needs GitHub.
    if (platform === "windows" && auth.state === "out") return signIn();
    if (stateOf(r) === "working") setAsk({ kind: "stop", id: r.id, action });
    else void act(r.id, action);
  };
  const askRemove = (r: Runner) => {
    if (r.registered && auth.state === "out") return signIn();
    setTyped("");
    setAsk({ kind: "remove", id: r.id });
  };
  /** Sets up one runner, or finishes one that was registered before an earlier try failed. */
  const setUp = async (
    { repo, labels, service }: Batch,
    name: string,
    more: boolean,
    again: boolean,
  ) => {
    if (again) {
      const { runners } = await invoke<Snapshot>("snapshot");
      const found = runners.find(
        (r) => r.registered && sameLabel(r.id, `${repo}/${name}`),
      );
      if (found) {
        const act = (action: string) =>
          invoke("runner_action", { id: found.id, action });
        if (service && !found.service) await act("service");
        if (service && !found.running) await act("start");
        return;
      }
    }
    await invoke("register_runner", {
      input: { repo, name, labels, service, more_copies: more },
    });
  };
  const finish = ({ repo, names }: Batch, ready: number) => {
    setBatch(undefined);
    if (ready) setSelected(`${repo}/${names[0]}`);
    setScreen((now) => (now === "new" ? "runner" : now));
  };
  const register = async (plan: Batch) => {
    if (busy) return;
    const { names } = plan;
    let { done } = plan;
    setError("");
    setBusy({ id: "", action: "register" });
    try {
      for (; done < names.length; done++) {
        setBatch({ ...plan, done, error: undefined });
        const again = !!plan.error && done === plan.done;
        await setUp(plan, names[done], done + 1 < names.length, again);
        await refresh().catch(() => {});
      }
      finish(plan, done);
    } catch (e) {
      await refresh().catch(() => {});
      // One runner has nothing to carry on with, so its form is simply open again.
      if (names.length === 1) {
        setBatch(undefined);
        setError(message(e));
      } else setBatch({ ...plan, done, error: message(e) });
    } finally {
      setBusy(undefined);
    }
  };
  const signOut = async () => {
    try {
      await invoke("sign_out");
      setAuth({ state: "out" });
      updates.forget();
    } catch (e) {
      setError(message(e));
    }
  };

  if (screen === "sign-in")
    return (
      <SignIn
        platform={platform}
        onConnected={(login, persistent) => {
          setAuth({ state: "in", login });
          setScreen(afterSignIn.current);
          if (!persistent)
            setError(
              "GitHub is connected until you quit. RunnerDeck couldn’t save the sign-in to your system’s credential store.",
            );
        }}
        onSkip={() => {
          localStorage.setItem(SKIPPED, "1");
          setScreen(
            afterSignIn.current === "new" ? "runner" : afterSignIn.current,
          );
        }}
      />
    );

  const shown = runners.filter((r) =>
    `${r.repo}/${r.name}`.toLowerCase().includes(filter.trim().toLowerCase()),
  );
  const repos = [...new Set(shown.map((r) => r.repo))];
  const others = (except?: string) => [
    ...new Map(
      runners
        .filter((r) => r.id !== except)
        .flatMap(labelsOf)
        .map((label) => [label.toLowerCase(), label]),
    ).values(),
  ];
  const asked = ask && runners.find((r) => r.id === ask.id);
  const failure = error && (
    <Banner tone="fail" title={error} onDismiss={() => setError("")} />
  );
  const notice = (
    <>
      {failure}
      {batch?.error && (
        <Banner
          tone="fail"
          title={`${batch.done} of ${batch.names.length} new runners are ready`}
          action="Continue"
          onAction={() => setScreen("new")}
        >
          {batch.names[batch.done]} couldn’t be set up.
        </Banner>
      )}
      {auth.state === "out" && (
        <Banner
          title="GitHub isn’t connected"
          action="Connect GitHub"
          onAction={() => signIn()}
        >
          You can still start and stop runners here. {auth.error}
        </Banner>
      )}
      {auth.state === "offline" && (
        <Banner
          title="RunnerDeck can’t reach GitHub"
          action="Try again"
          onAction={() => void checkAuth()}
        >
          {auth.error}
        </Banner>
      )}
    </>
  );
  return (
    <div className="app">
      <aside className="rail">
        <header className="rail-head">
          <img className="app-icon" src={icon} alt="" />
          <div>
            <div className="heading">RunnerDeck</div>
            <div className="small soft">
              {runners.length
                ? `${runners.filter((r) => r.running).length} of ${runners.length} running`
                : "No runners yet"}
            </div>
          </div>
          <Button
            variant="quiet"
            icon="settings"
            iconOnly="Settings"
            onClick={() => setScreen("settings")}
          />
        </header>
        <div className="rail-find">
          <TextField
            label="Find a runner"
            hideLabel
            icon="search"
            type="search"
            placeholder="Find a runner"
            value={filter}
            onChange={setFilter}
          />
        </div>
        <nav className="rail-list scroll" aria-label="Runners">
          {repos.map((repo) => (
            <div key={repo}>
              <h2 className="code-small soft wrap">{repo}</h2>
              {shown
                .filter((r) => r.repo === repo)
                .map((r) => (
                  <RunnerRow
                    key={r.id}
                    name={r.name}
                    state={stateOf(r)}
                    job={r.current_job}
                    selected={screen === "runner" && r.id === selected}
                    disabled={!!busy}
                    onSelect={() => open(r.id)}
                    onToggle={() => toggle(r)}
                  />
                ))}
            </div>
          ))}
          {runners.length > 0 && !shown.length && (
            <p className="body soft wrap">No runners match “{filter}”.</p>
          )}
        </nav>
        <div className="rail-foot">
          <Button
            icon="plus"
            block
            onClick={() =>
              auth.state === "out" ? signIn("new") : setScreen("new")
            }
          >
            New runner
          </Button>
        </div>
      </aside>
      {/* Stays mounted while it installs, so its form is still there if that fails. */}
      {(screen === "new" || registering || batch) && (
        <div className="page-slot" hidden={screen !== "new"}>
          {failure && <div className="page-notice">{failure}</div>}
          <NewRunner
            platform={platform}
            machine={machine}
            runners={runners}
            root={snapshot?.root ?? "~/runners"}
            others={others()}
            batch={batch}
            blocked={!!busy && !registering}
            onRegister={(plan) => void register(plan)}
            onCancel={() => setScreen("runner")}
            onStop={(plan) => finish(plan, plan.done)}
          />
        </div>
      )}
      {screen === "settings" && (
        <Settings
          login={auth.state === "in" ? auth.login : ""}
          signedIn={signedIn}
          platform={platform}
          version={version}
          root={snapshot?.root ?? "~/runners"}
          updates={updates}
          choice={choice}
          onTheme={choose}
          onSignIn={() => signIn("settings")}
          onSignOut={() => void signOut()}
          onClose={() => setScreen("runner")}
        />
      )}
      {screen === "runner" &&
        (runner ? (
          <RunnerPage
            key={runner.id}
            runner={runner}
            platform={platform}
            machine={machine}
            others={others(runner.id)}
            theme={theme}
            signedIn={signedIn}
            busy={!!busy}
            action={busy?.id === runner.id ? busy.action : ""}
            notice={notice}
            onToggle={() => toggle(runner)}
            onMode={(service) => setMode(runner, service)}
            onRemove={() => askRemove(runner)}
            onAddLabel={(labels) =>
              change(runner.id, "labels", () =>
                invoke("add_runner_labels", { id: runner.id, labels }),
              )
            }
            onRemoveLabel={(label) =>
              void change(runner.id, "labels", () =>
                invoke("remove_runner_label", { id: runner.id, label }),
              )
            }
            onSignIn={() => signIn()}
            onError={setError}
          />
        ) : (
          <main className="page page-runner scroll">
            {notice}
            {snapshot && (
              <div className="empty">
                <h1 className="page-title">No runners yet</h1>
                <p className="body soft">
                  Add one to run a repository’s GitHub Actions jobs on this
                  computer.
                </p>
                <Button
                  variant="primary"
                  icon="plus"
                  onClick={() =>
                    auth.state === "out" ? signIn("new") : setScreen("new")
                  }
                >
                  New runner
                </Button>
              </div>
            )}
          </main>
        ))}
      {ask?.kind === "stop" && asked && (
        <Dialog
          title={`${ask.action === "stop" ? "Stop" : "Restart"} ${asked.name}?`}
          cancel="Keep running"
          confirm={
            ask.action === "stop"
              ? "Stop and cancel job"
              : "Restart and cancel job"
          }
          busy={!!busy}
          onCancel={() => setAsk(undefined)}
          onConfirm={() => void act(asked.id, ask.action)}
        >
          {asked.current_job ? (
            <>
              It’s running <span className="code ink">{asked.current_job}</span>
              .{" "}
            </>
          ) : (
            "Its job just finished. "
          )}
          {ask.action === "stop"
            ? "Stopping now cancels a running job in GitHub."
            : "Changing how it starts restarts the runner and cancels a running job."}
        </Dialog>
      )}
      {ask?.kind === "remove" && asked && (
        <Dialog
          title={`Remove ${asked.name}?`}
          confirm="Remove runner"
          busy={!!busy}
          disabled={typed !== asked.name}
          onCancel={() => setAsk(undefined)}
          onConfirm={() => void act(asked.id, "destroy")}
        >
          <div className="stack gap-5">
            <span>
              This unregisters it from GitHub and deletes its folder, including
              job workspaces and logs. You can’t undo it.
            </span>
            <TextField
              label={`Type ${asked.name} to confirm`}
              mono
              value={typed}
              disabled={!!busy}
              onChange={setTyped}
            />
          </div>
        </Dialog>
      )}
    </div>
  );
}
