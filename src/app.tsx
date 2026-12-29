import { useEffect, useRef, useState } from "react";
import { Channel } from "@tauri-apps/api/core";
import icon from "../src-tauri/icons/128x128@2x.png";
import {
  invoke,
  runAction,
  type RunnerAction,
  type Interruption,
  labelsOf,
  message,
  sameLabel,
  splitLabels,
  stateOf,
  type Batch,
  type Platform,
  type Release,
  type Runner,
  type Snapshot,
} from "./api";
import { useInstalls } from "./installs";
import { duplicateName, NewRunner, type Prefill } from "./new-runner";
import { QueuePage, useQueue, type QueueContext } from "./queue";
import { RepoPage } from "./repo-page";
import { RunnerPage } from "./runner-page";
import { Settings } from "./settings";
import { SetupPage } from "./setup-page";
import { SignIn } from "./sign-in";
import { useTheme } from "./theme";
import {
  Banner,
  Button,
  Dialog,
  Icon,
  PendingRow,
  RunnerRow,
  TextField,
} from "./ui";

type Screen =
  "runner" | "repo" | "queue" | "new" | "setup" | "settings" | "sign-in";
/** `offline` means GitHub couldn't be reached, which says nothing about being signed in. */
type Auth =
  | { state: "checking" }
  | { state: "in"; login: string }
  | { state: "out"; error?: string }
  | { state: "offline"; error: string };
type Ask =
  | { kind: "stop"; identity:string; id: string; action: RunnerAction; warning:Interruption }
  | { kind: "remove"; identity:string; id: string };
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
  // The form keeps what was typed until it is opened afresh, so it has a number.
  const [form, setForm] = useState<{ key: number; prefill?: Prefill }>({
    key: 0,
  });
  const [setupId, setSetupId] = useState(0);
  const [openRepo, setOpenRepo] = useState("");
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
  const act = async (r: Runner, action: RunnerAction, accepted?:Interruption) => {
    let warning:Interruption|null=null;
    await change(r.id, action, async () => {warning = await runAction(r,action,accepted)});
    setAsk(warning ? {kind:"stop",id:r.id,identity:r.identity,action,warning}:undefined);
    setTyped("");
  };
  const open = (id: string) => {
    setSelected(id);
    setScreen("runner");
  };
  const toggle = (r: Runner) => {
    const state = stateOf(r);
    void act(r, state === "idle" || state==="working" ? "stop" : "start");
  };
  const setMode = (r: Runner, service: boolean) => {
    const action = service ? "service" : "foreground";
    // Windows registers the runner again to change this, which needs GitHub.
    if (platform === "windows" && auth.state === "out") return signIn();
    void act(r, action);
  };
  const askRemove = (r: Runner) => {
    if (r.registered && auth.state === "out") return signIn();
    setTyped("");
    setAsk({ identity:r.identity,kind: "remove", id: r.id });
  };
  const openForm = (prefill?: Prefill) => {
    setError("");
    setForm((old) => ({ key: old.key + 1, prefill }));
    if (auth.state === "out") signIn("new");
    else setScreen("new");
  };
  const openSetup = (id: number) => {
    setSetupId(id);
    setScreen("setup");
  };
  const installs = useInstalls(refresh, ({ id, repo, names }) => {
    if (screen !== "setup" || setupId !== id) return;
    open(`${repo}/${names[0]}`);
  });
  const { batches } = installs;
  const queue = useQueue(
    runners,
    signedIn,
    screen === "queue" || screen === "repo",
  );
  // Runners being set up have a row of their own until they are ready.
  const pending = batches.flatMap((batch) =>
    batch.names.slice(batch.done).map((name, i) => ({
      id: `${batch.repo}/${name}`,
      repo: batch.repo,
      name,
      batch,
      next: !i,
      state: batch.error
        ? i
          ? ("held" as const)
          : ("failed" as const)
        : !i && batch === batches.find((b) => !b.error)
          ? ("installing" as const)
          : ("waiting" as const),
    })),
  );
  const used = [...runners, ...pending];
  const duplicate = (r: Runner) =>
    openForm({
      title: `Duplicate ${r.name}`,
      hint: "Filled in with its repository, labels and start setting. Change anything before you register.",
      repo: r.repo,
      name: duplicateName(r, used),
      count: 1,
      labels: labelsOf(r),
      service: r.service,
    });
  const queueContext: QueueContext = {
    runners,
    pending,
    machine,
    busy: !!busy,
    onStart: (r) => void act(r, "start").then(queue.refresh),
    onAddLabels: (r, labels) =>
      void change(r.id, "labels", () =>
        invoke("add_runner_labels", { id: r.id,identity:r.identity, labels: labels.join(",") }),
      ).then(queue.refresh),
  };
  const editSetup = (batch: Batch) => {
    installs.drop(batch.id);
    openForm({
      title: "New runner",
      hint: `Filled in with the settings for ${batch.names[batch.done]}.`,
      repo: batch.repo,
      name: batch.names[batch.done],
      count: batch.names.length - batch.done,
      labels: splitLabels(batch.labels),
      service: batch.service,
    });
  };
  const stopSetup = (batch: Batch) => {
    installs.drop(batch.id);
    if (batch.done) open(`${batch.repo}/${batch.names[0]}`);
    else setScreen("runner");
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

  const asked = ask && runners.find((r) => r.id === ask.id && r.identity === ask.identity);
  useEffect(() => {
    if (ask && !asked) {
      setAsk(undefined);
      setTyped("");
    }
  }, [ask, asked]);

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

  const matches = (r: { repo: string; name: string }) =>
    `${r.repo}/${r.name}`.toLowerCase().includes(filter.trim().toLowerCase());
  const shown = runners.filter(
    (r) => matches(r) && !pending.some((p) => sameLabel(p.id, r.id)),
  );
  const shownPending = pending.filter(matches);
  const repos = [
    ...new Map(
      [...shown, ...shownPending].map((r) => [r.repo.toLowerCase(), r.repo]),
    ).values(),
  ];
  // Its last runner can be removed while it is open.
  const showRepo =
    screen === "repo" && used.some((r) => sameLabel(r.repo, openRepo));
  const setup = batches.find((batch) => batch.id === setupId);
  const failedSetup = batches.find((batch) => batch.error);
  const others = (except?: string) => [
    ...new Map(
      runners
        .filter((r) => r.id !== except)
        .flatMap(labelsOf)
        .map((label) => [label.toLowerCase(), label]),
    ).values(),
  ];
  const failure = error && (
    <Banner tone="fail" title={error} onDismiss={() => setError("")} />
  );
  const notice = (
    <>
      {failure}
      {snapshot?.issues.map((issue) => <Banner key={issue} tone="fail" title="Could not read a runner">{issue}</Banner>)}
      {failedSetup && (
        <Banner
          tone="fail"
          title={`${failedSetup.names[failedSetup.done]} couldn’t be set up`}
          action="Show"
          onAction={() => openSetup(failedSetup.id)}
        >
          {failedSetup.error}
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
                : pending.length
                  ? "Setting up your first runner"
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
        <div className="rail-nav">
          <button
            type="button"
            className="nav"
            aria-current={screen === "queue" ? "page" : undefined}
            onClick={() => setScreen("queue")}
          >
            <Icon name="list" />
            <span>Queue</span>
            <span className="small soft">
              {!!queue.queue?.jobs.length &&
                `${queue.queue.jobs.length} waiting`}
            </span>
          </button>
        </div>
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
              <h2>
                <button
                  type="button"
                  className="repo-head code-small"
                  title="Open repository page"
                  aria-current={
                    screen === "repo" && sameLabel(openRepo, repo)
                      ? "page"
                      : undefined
                  }
                  onClick={() => {
                    setOpenRepo(repo);
                    setScreen("repo");
                  }}
                >
                  {repo}
                </button>
              </h2>
              {shown
                .filter((r) => sameLabel(r.repo, repo))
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
              {shownPending
                .filter((r) => sameLabel(r.repo, repo))
                .map((r) => (
                  <PendingRow
                    key={r.id}
                    name={r.name}
                    state={r.state}
                    selected={
                      screen === "setup" && r.batch.id === setupId && r.next
                    }
                    onSelect={() => openSetup(r.batch.id)}
                  />
                ))}
            </div>
          ))}
          {used.length > 0 && !repos.length && (
            <p className="body soft wrap">No runners match “{filter}”.</p>
          )}
        </nav>
        <div className="rail-foot">
          <Button icon="plus" block onClick={() => openForm()}>
            New runner
          </Button>
        </div>
      </aside>
      {(screen === "new" ||
        screen === "queue" ||
        showRepo ||
        (screen === "setup" && setup)) && (
        <div className="page-slot">
          {failure && <div className="page-notice">{failure}</div>}
          {showRepo ? (
            <RepoPage
              key={openRepo}
              repo={openRepo}
              queue={queue}
              context={queueContext}
              signedIn={signedIn}
              onNew={() => openForm({ title: "New runner", repo: openRepo })}
              onShow={(r) => open(r.id)}
              onError={setError}
            />
          ) : screen === "queue" ? (
            <QueuePage
              state={queue}
              context={queueContext}
              signedIn={signedIn}
              onDuplicate={duplicate}
              onShow={(r) => open(r.id)}
              onSignIn={() => signIn("queue")}
              onError={setError}
            />
          ) : screen === "new" ? (
            <NewRunner
              key={form.key}
              platform={platform}
              machine={machine}
              used={used}
              root={snapshot?.root ?? "~/runners"}
              others={others()}
              prefill={form.prefill}
              onRegister={(batch) => openSetup(installs.add(batch))}
              onCancel={() => setScreen("runner")}
            />
          ) : (
            setup && (
              <SetupPage
                batch={setup}
                first={setup === batches.find((batch) => !batch.error)}
                onRetry={() => installs.retry(setup.id)}
                onEdit={() => editSetup(setup)}
                onStop={() => stopSetup(setup)}
              />
            )
          )}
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
          settingUp={batches.some((batch) => !batch.error)}
          choice={choice}
          onTheme={choose}
          onSignIn={() => signIn("settings")}
          onSignOut={() => void signOut()}
          onClose={() => setScreen("runner")}
        />
      )}
      {(screen === "runner" ||
        (screen === "setup" && !setup) ||
        (screen === "repo" && !showRepo)) &&
        (runner ? (
          <RunnerPage
            key={runner.identity}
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
            onDuplicate={() => duplicate(runner)}
            onAddLabel={(labels) =>
              change(runner.id, "labels", () =>
                invoke("add_runner_labels", { id: runner.id,identity:runner.identity, labels }),
              )
            }
            onRemoveLabel={(label) =>
              void change(runner.id, "labels", () =>
                invoke("remove_runner_label", { id: runner.id,identity:runner.identity, label }),
              )
            }
            onSignIn={() => signIn()}
            onError={setError}
          />
        ) : (
          <main className="page page-runner scroll">
            {notice}
            {snapshot && !runners.length && (
              <div className="empty">
                <h1 className="page-title">No runners yet</h1>
                <p className="body soft">
                  Add one to run a repository’s GitHub Actions jobs on this
                  computer.
                </p>
                <Button
                  variant="primary"
                  icon="plus"
                  onClick={() => openForm()}
                >
                  New runner
                </Button>
              </div>
            )}
          </main>
        ))}
      {ask?.kind === "stop" && asked && (
        <Dialog
          title={`${ask.action === "destroy" ? "Remove" : ask.action === "stop" ? "Stop" : "Restart"} ${asked.id}?`}
          cancel="Keep running"
          confirm={ask.action==="destroy"?"Remove runner":ask.action==="stop"?"Stop anyway":"Restart anyway"}
          busy={!!busy}
          onCancel={() => setAsk(undefined)}
          onConfirm={() => void act(asked, ask.action, ask.warning)}
        >
          {ask.warning.job ? <>It’s running <span className="code ink">{ask.warning.job}</span>. </> :
            ask.warning.busy ? "GitHub reports this runner is busy. " : "RunnerDeck couldn’t verify that this runner is idle. "}
          Continuing can cancel an active job.
          {ask.action==="destroy" && " This permanently deletes the runner and its workspace."}
        </Dialog>
      )}
      {ask?.kind === "remove" && asked && (
        <Dialog
          title={`Remove ${asked.id}?`}
          confirm="Remove runner"
          busy={!!busy}
          disabled={typed !== asked.name}
          onCancel={() => setAsk(undefined)}
          onConfirm={() => void act(asked, "destroy")}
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
