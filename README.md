# RunnerDeck

A desktop manager for repository-level GitHub Actions self-hosted runners on macOS, Windows and Linux. RunnerDeck uses Tauri, Rust, React and xterm.js.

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

Click **Sign in with GitHub**, continue to request a device code, and open GitHub in your browser. Enter the displayed code and authorize the app. RunnerDeck uses the OAuth Device Flow and the direct GitHub REST API. The app requests the `repo` scope to administer repository-level runners and read private releases. Tokens stay in the system credential store (Keychain, Windows Credential Manager or Secret Service) and are never passed to the webview. If the credential store is unavailable, the session remains in memory and must be reauthorized after the app quits. You can sign out in Settings.

The public OAuth Client ID is in `src-tauri/oauth-client-id.txt`. The OAuth app must have Device Flow enabled. Device Flow does not require a client secret in the desktop application.

## Runner management

- Search and select a repository you administer, choose a unique runner name, add optional labels, and optionally install a native service. RunnerDeck downloads and checksum-verifies the official GitHub runner package for your OS and CPU architecture.
- Add more custom labels from a registered runner's dashboard at any time. GitHub applies them to the existing registration, and RunnerDeck updates the displayed labels.
- Runners are grouped by repository. Each installation lives at `~/runners/owner/repo/runner-name` on macOS/Linux or `%USERPROFILE%\runners\owner\repo\runner-name` on Windows, supporting multiple runners per repository and avoiding collisions across owners.
- Start or stop a runner using the dashboard. Foreground runners have no external Terminal window. Their stdout and stderr are captured to `runnerdeck.log`. They can continue running if the app quits and reconnect when RunnerDeck reopens.
- On macOS, the official `svc.sh` installs a LaunchAgent. On Linux, RunnerDeck installs a systemd user service invoking the official `runsvc.sh`, starting at user login. On Windows the app uses the official runner's `config.cmd --runasservice`; Windows requires running RunnerDeck as Administrator for service configuration or mode changes, and service accounts may need additional permissions for jobs.
- Switch modes while stopped or running. A running runner restarts in its new mode. On Windows the runner registration must be removed and recreated to switch the official service setting, according to GitHub's runner lifecycle. Changing mode stops any active job, so switch when idle.
- The integrated terminal follows foreground output and native service logs. macOS uses LaunchAgent log files. Linux uses service stdout/stderr and the per-runner listener diagnostics. Windows uses per-runner listener diagnostics for Windows Services (console output from the native service is also available in the Application event log). The completed job counter persists across restarts and switches, counting all job outcomes reported by the runner. GitHub Actions workflow step logs remain available in GitHub's job view.
- Existing standard GitHub runners under the same `owner/repo/runner-name` directory layout are discovered when their repository URL and runner name match the directory. Stop externally launched foreground runners before adopting them.
- Destroy stops and unregisters the runner and deletes its local installation and jobs workspace after confirmation. OS-level service logs may be retained.

## Release channels

Feature branches merged into `main` publish a development prerelease with a version such as `v0.1.1-dev.12`. CI generates native Apple Silicon and Intel macOS archives, a Windows x64 NSIS installer, and Linux x64 Debian/AppImage packages. Use Conventional Commit PR titles (`feat: add runner import`, `fix: preserve logs`) so Release Please can determine the next stable version and changelog.

Release Please maintains its production release branch and pull request (`release-please--branches--main`, with a component suffix if applicable). Merge that release PR into `main` to publish a production release. The release workflow publishes the stable draft only after all application builds succeed.

The app defaults to production updates. In Settings, enable **Developer releases** to include prereleases. Check for updates and open the selected release's download page. Choose the package for your platform. GitHub authentication is required to access this private repository. Current macOS packages are ad-hoc signed and not notarized, and Windows installers are unsigned.

## Development verification

```sh
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

Run the opt-in real runner lifecycle test against an administrator-accessible test repository after signing in with RunnerDeck. On Windows, run the test elevated for service checks. The test creates a uniquely named temporary runner, tests foreground and service operation, and removes the runner afterward.

```sh
RUNNERDECK_TEST_REPO=owner/repo cargo test --manifest-path src-tauri/Cargo.toml live_runner_lifecycle -- --ignored --nocapture
```
