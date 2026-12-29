import { useEffect, useRef, useState } from "react";
import icon from "../src-tauri/icons/128x128@2x.png";
import {
  invoke,
  message,
  PLATFORM,
  type DevicePoll,
  type DevicePrompt,
  type Platform,
} from "./api";
import { Banner, Button, CopyButton, Icon, TextField } from "./ui";

export function SignIn({
  platform,
  onConnected,
  onSkip,
}: {
  platform: Platform;
  onConnected: (login: string, persistent: boolean) => void;
  onSkip: () => void;
}) {
  const [clientId, setClientId] = useState<string>();
  const [typedId, setTypedId] = useState("");
  const [device, setDevice] = useState<DevicePrompt>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const connected = useRef(onConnected);
  connected.current = onConnected;
  const mounted = useRef(true);
  const begin = async (id: string) => {
    setError("");
    setDevice(undefined);
    setBusy(true);
    try {
      const next = await invoke<DevicePrompt>("begin_sign_in", {
        clientId: id,
      });
      if (mounted.current) setDevice(next);
      else await invoke("cancel_sign_in");
    } catch (e) {
      if (mounted.current) setError(message(e));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };
  useEffect(() => {
    mounted.current = true;
    invoke<string>("oauth_client_id")
      .then((id) => {
        if (!mounted.current) return;
        setClientId(id);
        if (id) void begin(id);
      })
      .catch((e) => mounted.current && setError(message(e)));
    return () => {
      mounted.current = false;
      invoke("cancel_sign_in").catch(() => {});
    };
  }, []);
  useEffect(() => {
    if (!device) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const status = await invoke<DevicePoll>("poll_sign_in");
        if (!active) return;
        if (status.status === "connected")
          connected.current(status.login, status.persistent);
        else if (status.status === "expired") {
          setDevice(undefined);
          setError("That code expired or was declined.");
        } else timer = setTimeout(poll, status.interval * 1000);
      } catch (e) {
        if (!active) return;
        setDevice(undefined);
        setError(message(e));
      }
    };
    timer = setTimeout(poll, device.interval * 1000);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [device]);
  const needsId = clientId === "";
  return (
    <div className="app scroll">
      <main className="sign-in">
        <div>
          <img className="app-icon" src={icon} alt="RunnerDeck" />
          <div className="stack gap-3">
            <h1 className="display">Connect GitHub</h1>
            <p className="body soft">
              {needsId && !device
                ? "Enter the public Client ID of a GitHub OAuth app that has Device Flow turned on."
                : "Open GitHub in your browser, enter this code and approve RunnerDeck."}
            </p>
          </div>
          {error && <Banner tone="fail" title={error} />}
          {needsId && !device && (
            <TextField
              label="Client ID"
              mono
              value={typedId}
              onChange={setTypedId}
            />
          )}
          {(device || (!needsId && !error)) && (
            <div className="rd-code">
              <output
                className="rd-code-text"
                aria-label="GitHub device code"
                aria-busy={!device}
              >
                {device?.user_code ?? "····-····"}
              </output>
              {device && (
                <CopyButton text={device.user_code}>Copy code</CopyButton>
              )}
            </div>
          )}
          <div className="row gap-2">
            {device || (!error && !needsId) ? (
              <Button
                variant="primary"
                icon="external"
                disabled={!device}
                onClick={() =>
                  invoke("open_device_login").catch((e) => setError(message(e)))
                }
              >
                Open GitHub
              </Button>
            ) : (
              <Button
                variant="primary"
                busy={busy}
                disabled={needsId && !typedId.trim()}
                onClick={() => begin(clientId || typedId)}
              >
                {needsId ? "Get a code" : "Get a new code"}
              </Button>
            )}
            <Button variant="quiet" onClick={onSkip}>
              Not now
            </Button>
          </div>
          {device && (
            <p className="small soft" role="status">
              Waiting for you to approve. This page moves on by itself.
            </p>
          )}
        </div>
      </main>
      <aside className="sign-in-about">
        <h2 className="heading">What this allows</h2>
        <ul className="body">
          {[
            "Add and remove runners in repositories you administer",
            "Change labels on those runners",
            "Read which labels your workflows need",
            "Check for RunnerDeck updates",
          ].map((text) => (
            <li key={text}>
              <Icon name="check" />
              {text}
            </li>
          ))}
        </ul>
        <p className="small soft">
          GitHub lists this as the <span className="code-small ink">repo</span>{" "}
          scope. Your access token is kept in {PLATFORM[platform].store}, and
          you can sign out in Settings at any time.
        </p>
      </aside>
    </div>
  );
}
