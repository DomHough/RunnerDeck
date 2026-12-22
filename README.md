# RunnerDeck

A macOS desktop manager for repository-level GitHub Actions self-hosted runners. RunnerDeck uses Tauri, Rust, React and xterm.js.

## Run on macOS

Install [GitHub CLI](https://cli.github.com/), Node.js 22 or newer, Rust via rustup and the Xcode command-line tools. Authenticate GitHub CLI as a user with administrator access to the repositories you intend to manage. A classic personal access token needs repository access (`repo` for private repositories). Fine-grained credentials need repository Actions administration access. RunnerDeck uses the existing GitHub CLI authentication and does not store your GitHub token.

```sh
brew install gh node rustup
# Only if you have not authenticated already:
gh auth login
xcode-select --install

npm ci
npm run tauri dev
```

To build and install the native application locally:

```sh
npm run tauri build -- --bundles app
codesign --force --sign - --timestamp=none src-tauri/target/release/bundle/macos/RunnerDeck.app
open src-tauri/target/release/bundle/macos/RunnerDeck.app
```

## Runner management

- Register a repository using `owner/repo`, choose a unique runner name, add optional labels, and optionally install a macOS service. RunnerDeck downloads and checksum-verifies the official binary for your Mac's architecture.
- Your runners are grouped by GitHub repository. Each installation is located at `~/runners/owner/repo/runner-name`, allowing multiple runners per repository and avoiding collisions across repository owners.
- Start or stop a runner using the dashboard. Foreground runners run in the background of your desktop without an external Terminal window. Their stdout and stderr are captured to `runnerdeck.log`. They can continue running if the app quits and reconnect when RunnerDeck reopens.
- Service mode uses the official runner's `svc.sh` and macOS LaunchAgent. Switch modes while stopped or running. A runner that was running is restarted in its new mode. Changing modes stops any active job, so switch when idle.
- The integrated terminal follows foreground output and the service's stdout/stderr under `~/Library/Logs/actions.runner.*`. The completed job counter persists across restarts and mode changes, and counts all job outcomes reported in the runner's output. GitHub Actions workflow step logs remain available in GitHub's job view.
- Existing standard GitHub runners under the same `owner/repo/runner-name` directory layout are discovered when their repository URL and runner name match the directory. Stop externally launched foreground runners before adopting them.
- Destroy stops and unregisters your runner and deletes its local runner installation and jobs workspace after confirmation. Service logs are retained by macOS until removed separately.

## Release channels

Feature branches merged into `main` publish a development prerelease with a version such as `v0.1.1-dev.12`. CI builds native Apple Silicon and Intel macOS application archives. Use Conventional Commit PR titles (e.g. `feat: add runner import`, `fix: preserve logs`) so Release Please can track version bumps and generate the changelog.

Release Please maintains its production release branch and pull request (`release-please--branches--main`, with a component suffix if applicable). Merge that release PR into `main` to publish a production release. Release Please calculates the stable version and changelog from the accumulated conventional commits. The release workflow publishes the stable draft only after both application builds succeed.

The app defaults to production updates. In Settings, enable **Developer releases** to include prereleases. Check for updates and open the selected release's download page. Download the archive corresponding to your Mac, unzip it, and move the app to Applications. GitHub authentication is required to access this private repository. Releases currently use local/ad-hoc signing and are not notarized for general distribution.

## Development verification

```sh
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

To explicitly run the live smoke test against an admin-accessible repository, with a signed-in GitHub CLI, on a macOS desktop session:

```sh
RUNNERDECK_TEST_REPO=owner/repo cargo test --manifest-path src-tauri/Cargo.toml live_runner_lifecycle -- --ignored --nocapture
```

This creates a uniquely named temporary runner, tests foreground and service operation, and removes that runner afterward.
