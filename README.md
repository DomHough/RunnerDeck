# RunnerDeck

Run GitHub Actions jobs on your own Mac, Windows PC or Linux desktop. RunnerDeck installs GitHub’s official self-hosted runner, registers it with a repository and shows you what it’s doing. Manage several runners from one window, see why a job is waiting and follow a build down to the current step.

[Download the latest release](https://github.com/DomHough/RunnerDeck/releases/latest) · [Why RunnerDeck?](#why-runnerdeck) · [Requirements](#requirements) · [Install](#install) · [Set up a runner](#set-up-a-runner) · [Run a test job](#run-a-test-job) · [Troubleshooting](#troubleshooting)

![RunnerDeck showing four runners for a repository, one job waiting, and completion and failure counts by workflow](docs/images/repository.png)

*Screenshots show the RunnerDeck interface with sample repositories and jobs.*

## Why RunnerDeck?

One runner is straightforward to [set up by hand](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/add-runners). The work adds up when you need several on the same computer, especially when a build is queued and you're trying to work out which runner can take it.

| Task | Manual setup and management | With RunnerDeck |
| --- | --- | --- |
| Register a runner | Download and extract the package, then run the configuration script with a repository URL and a temporary token. | Choose a repository, labels and startup mode. RunnerDeck downloads, verifies and registers GitHub’s official runner. |
| Add capacity | Prepare a separate folder and repeat registration for each runner. | Select **Duplicate** to reuse settings or create up to 10 runners at once. Each gets its own workspace and shares the machine’s resources. |
| Diagnose a queued job | Compare the workflow’s `runs-on` labels with each runner’s labels and status. | Open **Queue** to see which local runners match, which are stopped and which labels are missing. |
| Investigate a failed build | Switch between the job on GitHub and the runner’s local logs. | Select a runner to inspect job steps, recent history and local output in one window. |

For example, a job requests `[self-hosted, runnerdeck-demo]`. One runner is idle but lacks `runnerdeck-demo`. Another has the label but is stopped. **Queue** shows the difference so you know which runner to start. GitHub still decides where the job runs.

## Requirements

- **GitHub access.** Use a GitHub.com account with admin access to the repository. GitHub Actions and repository-level self-hosted runners must be allowed. RunnerDeck manages runners on this computer, scoped to individual repositories.
- **A desktop that stays awake.** The runner needs [outbound HTTPS access to GitHub](https://docs.github.com/en/actions/reference/runners/self-hosted-runners#communication-requirements) on port 443. Allow enough CPU, memory and disk space for each concurrent job and its workspace.
- **Tools for your jobs.** Install whatever your workflows expect, such as Git, Docker or Xcode. You only need Rust and Node.js to [build RunnerDeck from source](CONTRIBUTING.md#build-locally) or if your jobs use them.

> [!WARNING]
> Workflows run code on your computer with the runner account’s permissions. [GitHub recommends private repositories for self-hosted runners](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/add-runners). Use a trusted repository and a dedicated machine or isolated environment. A pull request from a fork can put local files and credentials at risk.

## Install

| System | Download | What you need |
| --- | --- | --- |
| [macOS](#macos) | [Apple Silicon ZIP](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-arm64.zip) · [Intel ZIP](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-x64.zip) | macOS 11 or later for the GitHub runner |
| [Windows](#windows) | [x64 installer](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-windows-x64-setup.exe) | 64-bit Windows 10 or 11 with [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) |
| [Linux](#linux) | [x64 Debian package](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-linux-x64.deb) · [x64 AppImage](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-linux-x64.AppImage) | A Linux desktop compatible with the Ubuntu 24.04 build. Automatic startup requires a systemd user session. |

Download one package for your computer. The `.app.tar.gz` and `.sig` files are for automatic updates. macOS builds are ad-hoc signed and haven’t been notarized. Windows installers don’t have a publisher signature. These downloads may trigger security prompts.

<details>
<summary>Verify your download before opening it</summary>

Open [SHA256SUMS](https://github.com/DomHough/RunnerDeck/releases/latest/download/SHA256SUMS) from the same release. In your download folder, run the command for your file and compare the full hash with the entry for that filename. Letter case doesn’t matter. If the hashes differ, discard the file. A matching hash checks the download against the release, but doesn’t establish the publisher’s identity.

**macOS · Terminal**
```sh
shasum -a 256 RunnerDeck-arm64.zip
# For Intel Macs
shasum -a 256 RunnerDeck-x64.zip
```

**Windows · PowerShell**
```powershell
Get-FileHash .\RunnerDeck-windows-x64-setup.exe -Algorithm SHA256
```

**Linux · Terminal**
```sh
sha256sum RunnerDeck-linux-x64.deb
# For the AppImage
sha256sum RunnerDeck-linux-x64.AppImage
```

</details>

### macOS

1. Open **Apple menu → About This Mac**. Choose **Apple Silicon** if you see an Apple M-series chip or **Intel** if you see an Intel processor.
2. Double-click the ZIP in Finder. Drag **RunnerDeck.app** into **Applications**, then open it.
3. If macOS can’t verify the developer, check the download first. If you trust the source, follow [Apple’s instructions](https://support.apple.com/en-us/102445) under **System Settings → Privacy & Security → Open Anyway**. Stop if macOS reports malware or a damaged app.

### Windows

1. Run `RunnerDeck-windows-x64-setup.exe`. If Windows reports an unknown publisher, verify the file and its source before deciding whether to proceed. Leave SmartScreen enabled.
2. Follow the installer and launch **RunnerDeck** from Start. If prompted for WebView2, install Microsoft’s Evergreen Runtime.
3. For manual runners, use your regular account. To configure a Windows service or change startup mode, close RunnerDeck and choose **Run as administrator**. The service account needs access to the tools and files your jobs use.

### Linux

Choose one format. Run these commands from the folder where you saved the download.

**Ubuntu 24.04 and compatible Debian-based desktops** — install the package with APT so it can resolve dependencies, then open **RunnerDeck** from the applications menu.

```sh
sudo apt install ./RunnerDeck-linux-x64.deb
```

**AppImage** — move the file to a permanent folder, open a terminal there and run it as your regular user.

```sh
chmod +x RunnerDeck-linux-x64.AppImage
./RunnerDeck-linux-x64.AppImage
```

Some distributions need [FUSE support for AppImages](https://docs.appimage.org/user-guide/troubleshooting/fuse.html). A Secret Service-compatible desktop keyring lets RunnerDeck remember your GitHub session.

## Set up a runner

1. **Connect GitHub.** On first launch, select **Copy code**, then **Open GitHub**. Enter the code in your browser and authorize RunnerDeck. If you skipped sign-in, open **Settings → Connect GitHub**.
2. **Choose a repository.** Select **New runner**, search for a repository you administer and keep the suggested name or enter your own. Start with **How many** set to **1**.
3. **Add a label.** For the example below, type `runnerdeck-demo` and select **Add**. GitHub supplies `self-hosted`, the operating system and the CPU architecture automatically. Only add labels for capabilities the machine actually has.
4. **Choose when it starts.** Select **Manually** for a first test. **Automatically** starts the runner after setup and again at login on macOS and Linux, or at system startup on Windows.
5. Under **After each job**, choose **Keep registration** or **Re-register each job**.
6. Select **Register runner**. Keep RunnerDeck open while it downloads and verifies the runner package. For a manual runner, select **Start** once setup finishes. **Waiting for jobs** means it’s ready.

![New runner form showing a repository, numbered name, runner count, labels requested by workflows and startup options](docs/images/setup.png)

RunnerDeck requests GitHub’s `repo` OAuth scope for public and private repositories. The session is stored in macOS Keychain, Windows Credential Manager or the Linux keyring. If storage is unavailable, you’ll need to sign in again after quitting.

## Run a test job

In the trusted repository you selected, save this as `.github/workflows/runnerdeck-demo.yml` on the default branch. The custom label directs the job to a self-hosted runner that has both labels.

```yaml
name: RunnerDeck demo
on: workflow_dispatch
permissions: {}
jobs:
  hello:
    runs-on: [self-hosted, runnerdeck-demo]
    steps:
      - name: Identify the runner
        run: echo "Hello from ${{ runner.name }} on ${{ runner.os }}"
```

On GitHub, open **Actions → RunnerDeck demo → Run workflow**. Select the default branch and run it. Open your runner in RunnerDeck and check **Job** or **History**. The **Identify the runner** step should print your runner’s name and operating system.

![RunnerDeck following a build with completed steps and live output from the unit tests](docs/images/runner.png)

## Manage runners

| To… | In RunnerDeck |
| --- | --- |
| Find a waiting job | Open **Queue** to see which runners match, which are stopped and what labels are missing. It also lists runs that their workflow’s `concurrency` setting holds back, and the run each one waits for. GitHub decides which eligible runner receives the job. |
| Inspect a build | Select a runner. **Job** shows steps, **History** lists its last 100 jobs and **Runner output** shows local runner logs. **Open in GitHub** opens the job online. |
| Compare workflows | Select a repository name in the sidebar to see local job counts, typical wait times, failures and which runners match each workflow. |
| Run more jobs at once | Select **Duplicate** to reuse a runner’s settings, or set **How many** to create up to 10 runners. Each has its own workspace and shares the computer’s resources. |
| Pause work | Select **Pause all runners** in the sidebar or tray. For one runner, wait for its job to finish and select **Stop**. |
| Remove a runner | Select **Remove** and type its name to confirm. This unregisters the runner and deletes its local installation, history and job workspace. Back up anything you need first. |
| Update the app | Open **Settings → Update and restart** when an update is available. Stable releases are the default. Update checks work without signing in. |

Runner folders live under `~/runners/owner/repo/runner-name` on macOS and Linux, or `%USERPROFILE%\runners\owner\repo\runner-name` on Windows. RunnerDeck can discover existing standard runners in this layout when their registered repository and name match. Stop externally launched foreground runners before adopting them.

### One job per listener

When you register a runner, duplicate one or open a stopped runner, choose **After each job**. To change an existing registration, save the preference while the runner is stopped and select **Start**. RunnerDeck verifies the old registration is offline before replacing it. Existing listeners keep their launch options until you stop and start them through the updated app.

| Choice | What happens after a job |
| --- | --- |
| **Keep registration** (default) | RunnerDeck starts a fresh listener with the same GitHub ID. It uses the [runner’s single-job flag](https://github.com/actions/runner/blob/main/src/Runner.Listener/Runner.cs) (`--once`, or `ACTIONS_RUNNER_INPUT_ONCE=true` for services). GitHub has announced plans to deprecate this flag. |
| **Re-register each job** | GitHub [removes the ephemeral registration](https://docs.github.com/en/actions/reference/runners/self-hosted-runners#ephemeral-runners-for-autoscaling) after one job. RunnerDeck requests a fresh registration token and configures the same installation with `--ephemeral`, the same name and saved custom labels. Stay signed in with repository admin access. Renewal failures appear on the runner page and automatic retries wait 30 seconds. |

Both modes reuse the runner folder, local history, `_work`, tools and configured caches. Existing workspace cleanup policies and workflow steps can still delete files. Select **Keep files** to retain workspaces. Only run trusted workflows. A fresh GitHub ID does not isolate jobs from previous files or modifications to runner scripts.

A background helper continues checking for completed jobs after you quit. For automatic runners a login entry also starts the helper when you sign in to the computer. Keep RunnerDeck at its original path. Native service controls may require an elevated session. An explicit **Stop** cancels the next launch. If the listener exits without a recorded completion, inspect its output before restarting.

### Pause all runners

Choose **15 minutes**, **30 minutes**, **1 hour**, **2 hours**, a custom number of minutes or **Until I resume**. The timer starts when you confirm. The amber banner shows pending runners and lets you extend the deadline or resume early. The pause covers all registered runners managed by this user on this computer. Jobs on other machines and GitHub’s queue are unaffected.

Pausing blocks the next listener launch. Busy single-job listeners finish their job and exit. For idle listeners RunnerDeck checks local logs and GitHub before sending a stop. A job can still arrive during this check, and older listeners started without single-job mode may pick up another job. If GitHub is unavailable, check the pending list and sign in again if needed. **Stop immediately** can cancel jobs and lose unfinished work. Resuming starts only previously running listeners. Interrupted jobs need to be rerun separately.

RunnerDeck saves the pause, temporarily disables automatic startup for managed services and restores their settings on resume. Resume before registering, starting, removing or changing the startup mode of individual runners. Closing the window during a pause keeps the tray available where supported. Quitting during a timed pause leaves a background timer. A login entry checks the pause after reboot and stays installed while supervising automatic runners. If the deadline passes while the computer is off, restoration starts at your next login or when you reopen RunnerDeck. Keep the app at its original path. Windows services may require reopening RunnerDeck as Administrator, and Linux system services may prompt for authorization. Check the banner for failures before assuming every runner has stopped or restarted.

### Individual runner status

Local process state and GitHub availability appear separately. RunnerDeck checks the selected registration on job transitions, on focus, when opening Storage and every 30 seconds while visible and signed in. Results expire after 45 seconds. Before stopping, changing startup mode or removing a runner, RunnerDeck checks again. A busy job blocks the action. If status is unavailable, you must explicitly confirm that you want to proceed. Windows mode changes also need the current labels. A new job can start after a check.

### Workflow labels

While registering a runner or using **Labels → Add**, expand **Workflow sources** to see jobs and matrix variants on the repository’s default branch. Source links open the scanned commit. **Refresh workflows** requests a new scan. The scanner reads up to 50 files, 256 KB each and 2 MB total. It expands up to 256 variants per matrix and 1,024 overall. A partial scan shows a warning. Repeated requests share an in-memory cache of up to eight repositories per account.

All required labels must match one runner. Review suggestions before confirming that you trust the workflows and the machine supports the label. Groups, reusable workflows, dynamic expressions and custom selectors without an explicit self-hosted target may require manual review. **Recent job labels** shows up to 100 jobs from each of the three most recent runs, which can include other branches. These observations never add labels.

### Runner output

On macOS, **Disconnected** means the service is still loaded but its process exited. While open, RunnerDeck checks about once a minute and asks macOS to start the service again if no local listener or worker remains. After a restart it waits ten minutes before retrying that service. Choose **Start** to retry immediately or **Stop** to unload it and cancel retries. This check leaves foreground runners, unloaded services and live processes alone. If the service keeps exiting, check **Runner output** and confirm the registration still exists on GitHub.

Enable **Settings → Recover runners when RunnerDeck is closed** to keep checking while logged in, including after quitting the app. This installs a per-user LaunchAgent at `~/Library/LaunchAgents/dev.runnerdeck.app.recovery.plist` and a private copy of the executable under `~/Library/Application Support/dev.runnerdeck.app/runnerdeck-recovery`. It runs only the service check, without opening a window or running workspace cleanup. The app and helper share the ten-minute cooldown. Switch it off to unload the agent and remove both files. Toggle it off and on after updating to refresh the helper. The executable also accepts `--enable-recovery` and `--disable-recovery`.

The terminal loads when you open **Runner output**. It keeps 2,000 lines of scrollback and reads at most 64 KiB from each of the four most recently modified sources per request. Use **Older sources** to page through earlier files and **Back to live** to resume. On Windows services, **Import events** requests recent service events separately. RunnerDeck rotates its own logs at the next start after they reach 16 MiB and keeps one previous copy. Logs can exceed that threshold during a long run.

## Performance

Open **Performance** for CPU and memory charts with current and peak values. Choose 2, 10, 30 or 60 minutes. RunnerDeck samples the machine and workers about every three seconds while the desktop app runs, even on other screens or with the window hidden. Machine history covers up to an hour in memory and clears when you quit. Hiding the window pauses dashboard and terminal polling. Services and scheduled cleanup continue independently. It counts visible GitHub Runner.Worker processes, including workers outside the managed installations. If the executable path cannot be matched to a local runner, the worker appears as unmapped.

Hover over either chart to inspect the nearest recorded sample. Both charts highlight the same timestamp. Use the arrow keys to move between samples, Home or End to jump to an endpoint, and Escape to dismiss. Machine charts list the active workers and their steps. Worker charts show that worker’s step. Local worker diagnostics timestamp transitions to the second. Missing diagnostics, gaps and steps shorter than the sampling interval can leave a step unavailable. Generated shell commands appear as **Run script**.

**Workers** shows each worker’s PID, elapsed time, process count, CPU and RAM. Expand a worker to see its CPU and RAM charts. You can open several at once. Choose **Full job** for the entire recording, or select a shorter interval and drag the slider to browse it. The timeline shows elapsed time from worker startup. The totals include visible child processes such as compilers. Worker CPU counts 100% per logical core, while the CPU chart uses 100% for the whole machine. Resident memory totals can double-count shared pages. Short-lived or detached processes may be missed.

Expand the **Manual tuning guide** for a separate Cargo calculator. In the calculator, set **Job target** to see a warning when the active count exceeds it. **Shared** budgets half the logical cores for Cargo. **Dedicated** budgets all but one. The estimate divides this budget by the larger of the target and active counts, with at least one build slot per job. These locally saved preferences guide manual tuning. They leave runner services, workflow configuration and scheduling unchanged.

Expand a recording under **Recent jobs** to view its charts after the job finishes or RunnerDeck restarts. The app keeps the latest 100 completed worker recordings plus active workers in its local `worker-usage` folder. Each recording stores the runner ID when known, worker PID and start time, timestamps, CPU, resident bytes and filtered step labels. Older recordings can recover labels while their matching worker diagnostics remain available. Gaps indicate periods without samples, including time when the app was closed. Jobs that were never sampled have no recording. **Last seen** identifies recordings without a matching local job result.

Filter **Recent jobs** by runner to compare outcomes and durations. The panel checks the six newest local worker diagnostics per runner and shows up to five completed jobs. Duration spans worker startup to the recorded job result, excluding queue time. Missing, rotated or incomplete logs can leave gaps. History refreshes when the active worker list changes and roughly every 30 seconds. The UI receives no raw diagnostic text.

### Automatic resource management

Choose a **Build profile** under **Performance → Resource manager**. RunnerDeck adds GitHub’s local `ACTIONS_RUNNER_HOOK_JOB_STARTED` setting to registered runners and prepares new registrations. **No workflow edits are required.** Restart already-running listeners once when idle to load the setting. RunnerDeck never interrupts active jobs. A profile change takes effect for new jobs without another restart once the hook is loaded.

| Profile | Concurrent jobs | Logical core budget | Available memory reserve |
| --- | ---: | ---: | ---: |
| Personal | 1 | 50% | 6 GiB |
| Balanced | 2 | 75% | 4 GiB |
| Dedicated | 3 | 90% | 2 GiB |

**Off** is the default. Switching off releases queued jobs, disables admission immediately and removes RunnerDeck’s start setting. A valid script remains for listeners that have yet to restart. Existing third-party start hooks are left untouched and those runners are excluded. Completion hooks are independent. **Recheck runners** retries setup and reports conflicts. Keep the app installed at its configured path. Runners need the same OS account and application data directory as RunnerDeck. Services running under another identity are outside this pool.

The hook queues whole jobs in arrival order **after GitHub assigns a runner**. Open **Local queue** on the main **Queue** page, a repository page or under **Performance → Resource manager**. Each waiting job shows its workflow, run number and branch or tag when available. Select a linked run number to open that run in GitHub. Pull requests show their source branch. Choose **Do next** to move a waiting job to the front. Repository pages show only their own jobs with positions in the shared local queue. Jobs without a known repository appear in the main queue and Performance. Running jobs keep their allocations, and the other waiting jobs keep their relative order. This only affects local capacity and leaves GitHub’s queue unchanged. Waiting occupies the runner and counts toward workflow timeouts. This includes lightweight jobs, so avoid dependent jobs waiting for each other within the same pool. If the manager fails or the wait reaches 30 minutes, the hook warns and lets the job proceed unmanaged. An independent local monitor holds capacity until the original worker exits, including cancellation. The desktop can stay closed.

Slots derive from the logical core budget, rounded down to at least one. Simultaneous arrivals share capacity. Balanced and Dedicated reserve up to two slots for each later arrival. On eight logical cores with sufficient memory, Balanced gives two simultaneous jobs three slots each, or four then two if they start separately. When available memory is below the reserve (capped at half of RAM), only a single job can start with one slot. Active jobs keep their allocation. The hook appends `CARGO_BUILD_JOBS`, `RUST_TEST_THREADS` and `RUNNERDECK_THREADS` to GitHub’s environment file. Explicit step settings or tool flags can override them. Slot counts are parallelism hints. Job admission also covers non-Rust jobs, but their tools may ignore the hints.

The last 50 allocations retain local runner names, timing, slot count and sampled peak CPU and memory across the worker tree. Samples every three seconds can miss short processes and count shared memory more than once. Workflow names, run numbers and branches are discarded when the job leaves the queue. Allocation history includes the runner and repository when known. Command arguments and the full environment are never recorded. GitHub job results remain in **Recent jobs**. The optional `--manage-build` command wrapper skips its own queue inside an automatically managed job.

## Runner storage

Open **Storage** on the selected runner’s page to measure local files. Sizes are logical bytes, so hard links, sparse files and compression can affect how much disk space you recover. The breakdown groups common build and dependency directories, remaining workspace files, tools and actions, local logs, and other installation files. It excludes caches and logs outside the runner installation. When the volume reports less than 10 GiB free, the storage panel warns you.

**Clean workspace** asks for confirmation before permanently removing the entire `_work/<repository>` directory, including checkouts, ignored files and local edits. Registration, runner binaries, logs, tool caches and downloaded actions stay in place. Only standard `_work` installations are supported.

Choose a default under **Settings → Default workspace cleanup**. Each runner can inherit it or save a separate policy under **Storage**. RunnerDeck carries the override to the new GitHub ID during managed job renewals and changes between the two registration modes. An independently replaced registration starts with the default policy.

- **Keep files** is the initial default.
- **After each job** clears the workspace in the completion hook. Without a hook it waits until the runner stops and the completed job count exceeds the count at the last cleanup. Existing completed jobs count on first use.
- **After inactivity** waits for the specified hours since the latest workspace or worker log modification.
- **Workspace over** clears the workspace when its logical size exceeds the specified GiB threshold.

### Shared build cache

**Install once per user.** Open **Settings → Storage** and choose **Install sccache**. If a compatible copy is already available, RunnerDeck shows its path. You can install while jobs run. Installation leaves all runner settings unchanged.

**Configure a repository.** Select its name in the sidebar and open **Repository settings → Shared build cache**. Check how many local runners use each cache. Choose **On for all** or **Off for all** separately for Cargo home and npm together, and for the Rust compiler cache. Resolve any mixed settings before saving. To share everything, choose **On for all** for both. Wait for jobs to finish, stop all runners in the repository, then choose **Apply to all runners** and start them again. This updates current installations only. Turning caching off keeps cached files.

**Configure one runner.** Open its **Storage → Shared build cache** panel. The optional repository checkbox here applies compiler caching to peers while preserving their Cargo and npm settings.

Both panels can install sccache when enabling compiler caching. RunnerDeck downloads the official [sccache 0.23.0 release](https://github.com/mozilla/sccache/releases/tag/v0.23.0) for your platform, verifies its SHA-256 checksum against the value bundled with RunnerDeck and checks the executable version. The installation lives under RunnerDeck’s per-user application data folder and is reused across repositories. It needs internet access for the first download and leaves your system PATH unchanged.

Sharing is off by default. RunnerDeck adds a managed block to each installation’s `.env` and refuses conflicting settings. Jobs can override environment variables. Container jobs need access to the host paths and tools.

- **Cargo home and npm cache** sets `CARGO_HOME` and `npm_config_cache`. The fresh Cargo home has its own configuration, installed tools and credentials. Only share between jobs you trust with each other’s files. Avoid storing credentials there.
- **Rust compiler cache** uses the managed copy first. RunnerDeck also recognizes sccache 0.23.0 or later on the app’s PATH, in `~/.cargo/bin` or in a standard macOS Homebrew bin directory. RunnerDeck sets an absolute `RUSTC_WRAPPER`, a repository-specific server address and a common disk configuration. The compiler cache evicts old entries at a configurable limit (10 GiB by default). This limit excludes Cargo and npm. Incremental crates and linking can still require local work. Check [sccache’s Rust caveats](https://github.com/mozilla/sccache/blob/main/docs/Rust.md) for builds that embed absolute paths.

**Measure shared cache** shows logical storage under `~/.runnerdeck-cache/<repository hash>` and the running compiler server’s hits and misses as a hit rate and avoided compilation count. Server statistics reset on exit. Each runner keeps its checkout, `target` and `node_modules`. Workspace cleanup and disabling sharing leave the cache intact.

Stop all participating runners before changing the compiler limit or confirming **Clear shared cache**. Clearing removes Cargo registry and Git downloads, npm’s content cache and the compiler entries. It preserves configuration, Cargo credentials, installed tools and workspaces. The shared directory is scoped by GitHub owner and repository name. Clear it before reusing a repository name for unrelated work.

### Always-on services

In **Storage**, choose **After each job** or **Workspace over**, save the policy and select **Enable hook**. Restart the runner once after its current job finishes. The hook takes effect on the next listener start. Changing the policy thereafter needs no restart. **Disable hook** removes the setting and leaves an inactive script for any listener still using the old path. Restart to unload it.

RunnerDeck adds `ACTIONS_RUNNER_HOOK_JOB_COMPLETED` to the runner’s `.env` and preserves other entries. RunnerDeck leaves third-party hooks untouched. The desktop scheduler can still clean a stopped runner with a third-party hook. The script invokes the RunnerDeck executable directly, so keep it at the same path and run the service as the user who configured it. The desktop window can stay closed. RunnerDeck updates its completion hook during managed renewals. Reconfigure it after moving the executable or manually replacing the registration.

GitHub [runs the completion script synchronously](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/run-scripts) after workflow steps and before finishing the job. RunnerDeck verifies the calling worker and registration, moves the repository workspace aside, and waits for deletion to finish before returning. Cleanup time counts toward the job. A failed helper prints a warning and returns without changing the workflow result. Forced cancellation or a filesystem error can leave a detached `.runnerdeck-clean-*` directory. Inspect it while stopped. If the worker never reaches the hook, no cleanup occurs on that run.

The desktop scheduler checks roughly once a minute while open. It skips hook-managed job and size policies, including before the first restart. Inactivity cleanup always waits for a stopped runner. Manual and scheduled cleanup require a stopped local runner and fresh GitHub confirmation that it is offline with no active job. Sign in for verification. RunnerDeck never stops a runner for cleanup.

Cleanup checks the repository workspace without walking unrelated tool caches. It checks the files again after the GitHub request, then verifies the detached tree before removing it. A change detected during verification leaves the files in place or in a recovery directory. **Storage** lists detached folders and the last recorded cleanup result. Empty files and directories count as a workspace even at zero bytes. Hook and desktop cleanup share a completed-job marker. Keep local edits outside automatically cleaned workspaces. An unrelated program can still write after the last check.

## Troubleshooting

- **Repository missing?** Check that you signed in to the right GitHub account, have admin access and can use the OAuth app in that organization.
- **Job stuck in the queue?** Check the runner is online and has every label in `runs-on`. A job targeting `ubuntu-latest` uses a GitHub-hosted machine. Use the [test job](#run-a-test-job) to check your local setup. Dynamic labels and runner groups may only be known when GitHub schedules a job.
- **Works manually but fails as a service?** Check the service account’s file access and executable search path. On Linux, check that systemd user services are available. On Windows, changing service mode re-registers the runner.
- **Missing output?** Local step logs can arrive in batches. The step preview shows up to 400 lines and 512 KiB. Check **Runner output** for listener errors and **Open in GitHub** for the complete job log.

## License

RunnerDeck is available under the [MIT License](LICENSE). The bundled [Spline Sans fonts](public/licenses/) retain their own licenses.

[Build and contribute](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/DomHough/RunnerDeck/issues)
