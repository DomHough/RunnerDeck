import { useEffect } from "react";
import { PLATFORM, type Platform, type Release } from "./api";
import type { ThemeChoice } from "./theme";
import { Button, Segmented, Switch } from "./ui";

const THEMES: { value: ThemeChoice; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];
export type Updates = {
  /** Null when this channel has no releases, undefined before a check. */
  release?: Release | null;
  checking: boolean;
  error: string;
  /** Progress of an install, empty when none is running. */
  installing: string;
  dev: boolean;
  check: () => void;
  install: (version: string) => void;
  view: (url: string) => void;
  setDev: (dev: boolean) => void;
};

function updateWords(updates: Updates, version: string, signedIn: boolean) {
  const { release, checking, error, installing } = updates;
  const have = `Version ${version || "…"}`;
  if (!signedIn) return [have, "Connect GitHub to check for updates."];
  if (checking) return [have, "Checking for updates…"];
  if (release?.newer)
    return [
      `Version ${release.version} is ready`,
      installing ||
        error ||
        (release.installable
          ? `You have ${version}.`
          : `You have ${version}. This update needs a manual download.`),
    ];
  if (error) return [have, error];
  if (release === null) return [have, "No releases on this channel yet."];
  return [have, release ? "You have the latest version." : ""];
}

export function Settings({
  login,
  signedIn,
  platform,
  version,
  root,
  updates,
  settingUp,
  choice,
  onTheme,
  onSignIn,
  onSignOut,
  onClose,
}: {
  login: string;
  signedIn: boolean;
  platform: Platform;
  version: string;
  root: string;
  updates: Updates;
  /** Updating restarts RunnerDeck, which would cut off runners being set up. */
  settingUp: boolean;
  choice: ThemeChoice;
  onTheme: (choice: ThemeChoice) => void;
  onSignIn: () => void;
  onSignOut: () => void;
  onClose: () => void;
}) {
  const { release, checking } = updates;
  const installing = !!updates.installing;
  useEffect(() => {
    if (signedIn && !installing && !checking) updates.check();
  }, [signedIn]);
  const [title, note] = updateWords(updates, version, signedIn);
  return (
    <main className="page scroll">
      <div className="settings">
        <div className="settings-head">
          <h1 className="page-title">Settings</h1>
          <Button
            variant="quiet"
            icon="close"
            iconOnly="Close settings"
            onClick={onClose}
          />
        </div>
        <section>
          <h2 className="heading">GitHub</h2>
          <div className="setting">
            <div className="stack gap-1">
              <span className="label">
                {signedIn ? `Signed in as ${login}` : "Not connected"}
              </span>
              <span className="small soft">
                {signedIn
                  ? `Your access token is in ${PLATFORM[platform].store}. Runners keep working if you sign out.`
                  : "Connect GitHub to add, remove and label runners."}
              </span>
            </div>
            <Button
              disabled={installing}
              onClick={signedIn ? onSignOut : onSignIn}
            >
              {signedIn ? "Sign out" : "Connect GitHub"}
            </Button>
          </div>
        </section>
        <section>
          <h2 className="heading">Updates</h2>
          <div className="stack" style={{ gap: 24 }}>
            <div className="setting">
              <div className="stack gap-1">
                <span className="label">{title}</span>
                <span className="small soft wrap" role="status">
                  {note}
                  {settingUp &&
                    release?.installable &&
                    release.newer &&
                    " You can update once your new runners are ready."}
                </span>
              </div>
              <div className="row gap-2">
                {release?.newer ? (
                  <>
                    <Button
                      variant={release.installable ? "quiet" : "primary"}
                      icon="external"
                      disabled={installing}
                      onClick={() => updates.view(release.url)}
                    >
                      {release.installable ? "View release" : "Open download"}
                    </Button>
                    {release.installable && (
                      <Button
                        variant="primary"
                        busy={installing}
                        disabled={settingUp}
                        onClick={() => updates.install(release.version)}
                      >
                        {installing
                          ? "Installing update"
                          : "Update and restart"}
                      </Button>
                    )}
                  </>
                ) : (
                  signedIn && (
                    <Button busy={checking} onClick={updates.check}>
                      Check for updates
                    </Button>
                  )
                )}
              </div>
            </div>
            <Switch
              label="Developer releases"
              hint="Include pre-release builds in update checks."
              checked={updates.dev}
              disabled={installing || checking}
              onChange={updates.setDev}
            />
          </div>
        </section>
        <section>
          <h2 className="heading">Appearance</h2>
          <div>
            <Segmented
              label="Theme"
              options={THEMES}
              value={choice}
              onChange={onTheme}
            />
          </div>
        </section>
        <section>
          <h2 className="heading">Runner folder</h2>
          <div className="stack gap-1">
            <span className="code wrap">{root}</span>
            <span className="small soft">
              Each runner lives in its own folder here, by owner, repository and
              name.
            </span>
          </div>
        </section>
      </div>
    </main>
  );
}
