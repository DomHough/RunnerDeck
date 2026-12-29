# RunnerDeck

A desktop manager for repository-level GitHub Actions self-hosted runners on macOS, Windows and Linux. RunnerDeck uses Tauri, Rust, React and xterm.js.

## Download RunnerDeck

Choose a package from the [latest stable release](https://github.com/DomHough/RunnerDeck/releases/latest).

| Platform | Download | Installation |
| --- | --- | --- |
| macOS · Apple Silicon | [RunnerDeck-arm64.zip](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-arm64.zip) | Unzip and move RunnerDeck to Applications. |
| macOS · Intel | [RunnerDeck-x64.zip](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-x64.zip) | Unzip and move RunnerDeck to Applications. |
| Windows · x64 | [RunnerDeck-windows-x64-setup.exe](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-windows-x64-setup.exe) | Run the installer. WebView2 is required. |
| Ubuntu · x64 | [RunnerDeck-linux-x64.deb](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-linux-x64.deb) | Run `sudo apt install ./RunnerDeck-linux-x64.deb`. |
| Linux · x64 | [RunnerDeck-linux-x64.AppImage](https://github.com/DomHough/RunnerDeck/releases/latest/download/RunnerDeck-linux-x64.AppImage) | Run `chmod +x RunnerDeck-linux-x64.AppImage`, then launch the file. |

Linux packages are built on Ubuntu 24.04. Older distributions may lack required libraries. macOS builds are ad-hoc signed without notarization and Windows installers are unsigned, so you may see an OS security warning. Compare the download's SHA-256 hash with [SHA256SUMS](https://github.com/DomHough/RunnerDeck/releases/latest/download/SHA256SUMS). The `.sig` and `.app.tar.gz` files are for the in-app updater.

## Build locally

Install Node.js 22 or newer and Rust via rustup. Platform prerequisites are listed in the [Tauri installation guide](https://v2.tauri.app/start/prerequisites/).

- **macOS:** Xcode command-line tools (`xcode-select --install`).
- **Windows:** Visual Studio C++ Build Tools and Microsoft Edge WebView2.
- **Linux:** on Debian or Ubuntu, install `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libdbus-1-dev libxdo-dev` and the distribution's compiler tools. Runner service mode uses systemd. A Secret Service-compatible desktop keyring keeps GitHub sessions across restarts.

```sh
npm ci
npm run tauri dev
```

Build a native installable bundle on the target platform:

```sh
npm run tauri build
```

For a local macOS application bundle specifically, run `npm run tauri build -- --bundles app` and open `src-tauri/target/release/bundle/macos/RunnerDeck.app`. For unsigned local development builds, `codesign --force --sign - --timestamp=none src-tauri/target/release/bundle/macos/RunnerDeck.app` creates an ad-hoc signature.

## GitHub sign-in

The first launch opens **Connect GitHub** with a device code. Click **Open GitHub**, enter the code in your browser and authorize the app. If you skip this, use **Connect GitHub** later from the main window or Settings. RunnerDeck uses the OAuth Device Flow and the direct GitHub REST API. The app requests the `repo` scope to administer runners on public and private repositories. Tokens stay in the system credential store (Keychain, Windows Credential Manager or Secret Service) and are never passed to the webview. If the credential store is unavailable, the session remains in memory and must be reauthorized after the app quits. You can sign out in Settings.

The public OAuth Client ID is in `src-tauri/oauth-client-id.txt`. The OAuth app must have Device Flow enabled. Device Flow does not require a client secret in the desktop application.

## Runner management

- Click **New runner** and choose a repository you administer from the searchable list. The name is numbered for you (`repo-01`, `repo-02`) and can be changed. Add optional labels and choose whether the runner starts manually or automatically as a native service. Runners that start automatically start as soon as they are set up. RunnerDeck downloads and checksum-verifies the official GitHub runner package for your OS and CPU architecture.
- Set **How many** to create up to 10 copies at once with the same labels and start setting. Names count up from the first one and skip names already in use. If one fails, the finished runners stay and **Try again** carries on with the rest.
- Runners are set up in the background, one after another. They show in the sidebar while they install, and you can use other runners or register more meanwhile. Keep RunnerDeck open until they are ready.
- **Duplicate** on a runner's page opens the form filled in with its repository, labels and start setting, and the next free number. Job history and files stay with the original.
- GitHub sends a job only to a runner that has every label in the job's `runs-on`. RunnerDeck reads the repository's workflow files and shows which ones a runner can take, which labels it is missing, and which need a different kind of machine. Click a missing label to add it. Labels chosen while a workflow runs, and runner groups, can't be read from the file and are marked as such.
- Add or remove custom labels on a registered runner at any time. The change is made on GitHub's existing registration, and labels changed on GitHub are picked up when you open the runner. The `self-hosted`, OS and architecture labels come from the runner itself and can't be removed.
- Runners are grouped by repository. Each installation lives at `~/runners/owner/repo/runner-name` on macOS/Linux or `%USERPROFILE%\runners\owner\repo\runner-name` on Windows, supporting multiple runners per repository and avoiding collisions across owners.
- Start or stop a runner from its page or the sidebar, which shows the job each runner is working on. RunnerDeck asks before anything that would cancel a running job. Foreground runners have no external Terminal window. Their stdout and stderr are captured to `runnerdeck.log`. They can continue running if the app quits and reconnect when RunnerDeck reopens.
- On macOS, the official `svc.sh` installs a LaunchAgent. On Linux, RunnerDeck installs a systemd user service invoking the official `runsvc.sh`, starting at user login. On Windows the app uses the official runner's `config.cmd --runasservice`; Windows requires running RunnerDeck as Administrator for service configuration or mode changes, and service accounts may need additional permissions for jobs.
- Switch between **Manually** and **Automatically** while stopped or running. A running runner restarts in its new mode. On Windows the runner registration must be removed and recreated to switch the official service setting, according to GitHub's runner lifecycle. Changing mode stops any active job, so switch when idle.
- A runner's page follows its job: every step with its status and time, the output of the step under way, and a link to the job on GitHub. The output comes from the log the runner keeps on this computer while the job runs, and can lag because the runner writes it in blocks. Once the job has ended, a failed step's output is read from GitHub. Steps need a GitHub sign-in.
- **History** lists the runner's last 100 jobs with result, workflow, branch, duration and time, each linked to GitHub. RunnerDeck looks in the repository's latest runs for jobs that finished while it was closed. Older ones can stay without a link.
- **Queue** lists the jobs GitHub is holding for self-hosted runners in every repository that has one here: those a runner will take, and those none can take as things are, with a way to start the runner or add the label where that helps. GitHub decides the order, and a job that depends on another only appears once that one is done.
- Click a repository's name in the sidebar for its page: jobs completed, the typical job and waiting time, its queue, its runners, and how often each workflow runs, fails and how long it takes. The numbers cover jobs done by the runners on this computer, and leave with a runner when it is removed. Times and workflows come from the last 100 jobs of each runner.
- **Runner output** follows foreground output and native service logs. macOS uses LaunchAgent log files. Linux uses service stdout/stderr and the per-runner listener diagnostics. Windows uses per-runner listener diagnostics for Windows Services (console output from the native service is also available in the Application event log). The completed job counter and the job history persist across restarts and switches, covering all job outcomes reported by the runner. GitHub Actions workflow step logs remain available in GitHub's job view.
- Existing standard GitHub runners under the same `owner/repo/runner-name` directory layout are discovered when their repository URL and runner name match the directory. Stop externally launched foreground runners before adopting them.
- **Remove** stops and unregisters the runner and deletes its local installation and jobs workspace after you type its name. OS-level service logs may be retained.

## Contributing and releases

Use [Conventional Commits](https://www.conventionalcommits.org/) for every commit and PR title. For example, use `feat: add runner import` for a feature, `fix: preserve logs` for a fix or `feat!: change the configuration format` for a breaking change. Squash merge with the PR title. CI checks the titles and runs the frontend build and Rust tests on GitHub-hosted macOS (Apple Silicon and Intel), Windows and Ubuntu runners.

Release Please reads the commit type on `main` to decide whether to open or update a release PR.

| Commit type | Release |
| --- | --- |
| `feat` | Minor |
| `fix`, `perf`, `revert` | Patch |
| `docs`, `test`, `ci`, `style`, `refactor`, `chore`, `build` | None |
| Any type with `!` or a `BREAKING CHANGE:` footer | Major |

Use `docs:` and `test:` for documentation and tests alone. Use `chore:` for routine dependency updates and `build:` for tooling. If a dependency update fixes a vulnerability in the app or a packaging change fixes installation, use `fix:`. Reserve `revert:` for undoing a shipped change.

When a release PR is ready, review its changelog and version changes, then squash merge it to create a stable draft. All four builds must finish before the workflow publishes the installers, update signatures and checksums. If a job fails, rerun the failed jobs in the same run. For a development build, run **Release RunnerDeck** on `main` with the prerelease option selected.

**Settings** checks for updates when you open it. Click **Update and restart** to install one. RunnerDeck downloads the matching macOS app, Windows NSIS installer, Linux AppImage or Debian package, verifies its signature and version, installs it and restarts. The OS may ask for administrator approval. Production is the default. Enable **Developer releases** to include prereleases. Older builds need one manual upgrade to get the updater. Releases without a matching signed package offer a manual download.

The release workflow signs the final packages with the GitHub Actions secret `RUNNERDECK_UPDATE_KEY` and uploads a matching `.sig` file for each. The public key is pinned in `src-tauri/tauri.conf.json`. Keep the private key backed up outside the repository. Changing the key requires a transition release signed with the previous key. These update signatures are separate from OS signing. macOS packages are ad-hoc signed and not notarized, and Windows installers lack Authenticode signatures.

## Development verification

```sh
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

Run the opt-in real runner lifecycle test against an administrator-accessible test repository after signing in with RunnerDeck. On Windows, run the test elevated for service checks. The test creates a uniquely named temporary runner, tests foreground and service operation, and removes the runner afterward.

```sh
RUNNERDECK_TEST_REPO=owner/repo cargo test --manifest-path src-tauri/Cargo.toml live_runner_lifecycle -- --ignored --nocapture
```
