# Contributing to RunnerDeck

For packaged downloads and first-run instructions, see the [README](README.md).

## Build locally

Install Node.js 24 and Rust via rustup. Platform prerequisites are listed in the [Tauri installation guide](https://v2.tauri.app/start/prerequisites/).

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

The public OAuth Client ID is in `src-tauri/oauth-client-id.txt`. The OAuth app must have Device Flow enabled. Device Flow does not require a client secret in the desktop application.

## Development verification

```sh
npm run format:check
npm run lint
npm test
npm run build
node tests/ui.mjs
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path .github/verify-release/Cargo.toml
python3 .github/check-versions.py
actionlint -shellcheck=""
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

Use `npm run format` for frontend formatting. The version check uses Python 3.11 or newer. CI runs actionlint 1.7.12. Frontend tests mock the desktop commands and GitHub responses. The default Rust suite uses fixtures and temporary directories. The production UI test uses an installed Google Chrome in headless mode. Run it together with a fresh build using `npm run test:ui`. It exercises a mock desktop bridge, including workflow parsing, cleanup confirmation, updates and repeated terminal disposal. The test checks JavaScript heap size, DOM nodes and event listeners after garbage collection.

Run `npm run test:ui -- --soak` for 300 terminal open and close cycles. It waits for fresh output and terminal removal each time, then samples memory and listeners periodically. For native memory measurements, include the app and its web content, GPU and networking processes. Compare identical work and include a cooldown with the window hidden. Keep resident memory and macOS footprint separate.

For a two-hour browser test, run `npm run build && node benchmarks/terminal-soak.mjs 120 > terminal-soak.jsonl`. The argument sets the duration in whole minutes. One Chrome page repeatedly switches between a populated terminal and 100 history rows, streams updates and then idles. The test uses synthetic log data and a mock desktop bridge. Each line records the workload counts, cumulative renderer task CPU seconds, heap size before and after garbage collection, backing buffers, DOM nodes and listeners. Compare retained memory at the same point in each cycle. These samples exclude Rust and WebKit.

For local performance checks, use `cargo test --locked --manifest-path src-tauri/Cargo.toml --bin runnerdeck benchmark_ -- --ignored --nocapture --test-threads=1`. This creates 20,000 temporary tool files and, on macOS, times scans of 4 and 20 synthetic service registrations. The fixtures never start services. Run the same profile on the same machine and report the load alongside the timings. The read-only performance test accepts comma-separated runner IDs in `RUNNERDECK_SAMPLE_IDS`. It prints local job timings with `--nocapture`.

Development and installed builds normally share runner data. For isolated manual tests use a separate OS account or temporary runner and application support roots. Avoid opening an older build against newer installations. Unsupported metadata versions are skipped by current builds.

Run the opt-in real runner lifecycle test against an administrator-accessible test repository after signing in with RunnerDeck. On Windows, run the test elevated for service checks. The test creates a uniquely named temporary runner, tests foreground and service operation, and removes only the installation created by the test. If it cannot confirm that a running listener is idle, cleanup stops. Check the temporary runner before removing it manually.

```sh
RUNNERDECK_TEST_REPO=owner/repo cargo test --manifest-path src-tauri/Cargo.toml live_runner_lifecycle -- --ignored --nocapture
```

### Live pause and resume

On macOS, run `tests/live/run.sh` with Rust via rustup, Python 3, Node, npm and an authenticated GitHub CLI. The active GitHub account must own a dedicated private repository named `RunnerDeck-Live-Test`. Its only workflow must be an exact copy of [continuity.yml](tests/live/continuity.yml) at `.github/workflows/continuity.yml` on the default branch. Start with no registered runners. Keep write access restricted to trusted users because jobs execute on your machine.

The script runs Keep registration and Re-register each job sequentially in separate temporary home directories. It pauses a busy foreground runner, checks that the next job stays queued, then resumes and lets a third job run automatically. It verifies GitHub runner IDs, local job history, workspace and tool files, and offline Cargo and npm cache reuse. It removes each test registration and leaves the repository available for reuse. If interrupted, check the test repository for the printed runner name and inspect the temporary folder before removing it.

## Commits and releases

Use [Conventional Commits](https://www.conventionalcommits.org/) for every commit and PR title. For example, use `feat: add runner import` for a feature, `fix: preserve logs` for a fix or `feat!: change the configuration format` for a breaking change. Squash merge with the PR title. CI checks the titles and runs the frontend build and Rust tests on GitHub-hosted macOS (Apple Silicon and Intel), Windows and Ubuntu runners.

Release Please reads the commit type on `main` to decide whether to open or update a release PR.

| Commit type | Release |
| --- | --- |
| `feat` | Minor |
| `fix`, `perf`, `revert` | Patch |
| `docs`, `test`, `ci`, `style`, `refactor`, `chore`, `build` | None |
| Any type with `!` or a `BREAKING CHANGE:` footer | Major |

Use `docs:` and `test:` for documentation and tests alone. Use `chore:` for routine dependency updates and `build:` for tooling. If a dependency update fixes a vulnerability in the app or a packaging change fixes installation, use `fix:`. Reserve `revert:` for undoing a shipped change.

When a release PR is ready, review its changelog and version changes, then squash merge it to create a stable draft. The workflow checks the exact release commit on all four platforms before packaging. Before publishing, it verifies the signature, signed filename and signed version of all seven packages, including both macOS ZIPs. A validation failure leaves the stable release in draft. If a job fails, rerun the failed jobs in the same run.

Each ordinary PR merged into `main` automatically builds a signed development prerelease from that merge commit. The tag uses the next patch version and workflow run number, for example `v1.1.1-dev.26`. These builds leave the latest stable download unchanged. Direct pushes and merges from `release-please--*`, `release`, `release/*` or `release-*` branches do not trigger automatic prereleases. For an extra development build, run **Release RunnerDeck** on `main` with the prerelease option selected.

The release workflow signs the final packages with the GitHub Actions secret `RUNNERDECK_UPDATE_KEY` and uploads a matching `.sig` file for each. The public key is pinned in `src-tauri/tauri.conf.json`. Keep the private key backed up outside the repository. Changing the key requires a transition release signed with the previous key. These update signatures are separate from OS signing. macOS packages are ad-hoc signed and not notarized, and Windows installers lack Authenticode signatures.
