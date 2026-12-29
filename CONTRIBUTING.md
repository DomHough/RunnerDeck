# Contributing to RunnerDeck

For packaged downloads and first-run instructions, see the [README](README.md).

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

The public OAuth Client ID is in `src-tauri/oauth-client-id.txt`. The OAuth app must have Device Flow enabled. Device Flow does not require a client secret in the desktop application.

## Development verification

```sh
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

Run the opt-in real runner lifecycle test against an administrator-accessible test repository after signing in with RunnerDeck. On Windows, run the test elevated for service checks. The test creates a uniquely named temporary runner, tests foreground and service operation, and removes the runner afterward.

```sh
RUNNERDECK_TEST_REPO=owner/repo cargo test --manifest-path src-tauri/Cargo.toml live_runner_lifecycle -- --ignored --nocapture
```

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

When a release PR is ready, review its changelog and version changes, then squash merge it to create a stable draft. All four builds must finish before the workflow publishes the installers, update signatures and checksums. If a job fails, rerun the failed jobs in the same run. For a development build, run **Release RunnerDeck** on `main` with the prerelease option selected.

The release workflow signs the final packages with the GitHub Actions secret `RUNNERDECK_UPDATE_KEY` and uploads a matching `.sig` file for each. The public key is pinned in `src-tauri/tauri.conf.json`. Keep the private key backed up outside the repository. Changing the key requires a transition release signed with the previous key. These update signatures are separate from OS signing. macOS packages are ad-hoc signed and not notarized, and Windows installers lack Authenticode signatures.
