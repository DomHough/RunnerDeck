use super::{err, state_dir, Result};
use reqwest::{blocking::Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    error::Error,
    fs,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const KEYCHAIN: &str = "dev.runnerdeck.github";
const DEFAULT_CLIENT_ID: &str = include_str!("../oauth-client-id.txt");
static FLOW: Mutex<Option<DeviceFlow>> = Mutex::new(None);
#[derive(Default)]
struct Session {
    token: Option<Credentials>,
    signed_out: bool,
    epoch: u64,
}
static SESSION_TOKEN: std::sync::LazyLock<Mutex<Session>> =
    std::sync::LazyLock::new(Default::default);
impl Session {
    fn connect(&mut self, credentials: Credentials) {
        self.epoch = self.epoch.wrapping_add(1);
        self.signed_out = false;
        self.token = Some(credentials);
    }
    fn disconnect(&mut self, delete: impl FnOnce() -> Result<()>) -> Result<()> {
        self.epoch = self.epoch.wrapping_add(1);
        self.signed_out = true;
        self.token = None;
        delete()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Credentials {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<u64>,
    client_id: String,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Credentials {
    fn from_response(data: &Value, client_id: String) -> Result<Self> {
        Ok(Self {
            access_token: data["access_token"]
                .as_str()
                .ok_or("GitHub did not return an access token")?
                .to_owned(),
            refresh_token: data["refresh_token"].as_str().map(str::to_owned),
            expires_at: data["expires_in"].as_u64().map(|seconds| now() + seconds),
            client_id,
        })
    }
    fn expired(&self) -> bool {
        self.expires_at.is_some_and(|expiry| expiry <= now() + 30)
    }
    fn persist(&self) -> bool {
        serde_json::to_string(self).ok().is_some_and(|json| {
            credential()
                .and_then(|entry| entry.set_password(&json).map_err(err))
                .is_ok()
        })
    }
}

struct DeviceFlow {
    client_id: String,
    device_code: String,
    expires: Instant,
    next_poll: Instant,
    interval: Duration,
}
#[derive(Serialize, Deserialize)]
pub struct DevicePrompt {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Poll {
    Pending { interval: u64 },
    Connected { login: String, persistent: bool },
    Expired,
}

fn http_error(error: reqwest::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}
pub fn client() -> Result<Client> {
    static CLIENT: std::sync::OnceLock<Result<Client>> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .user_agent("RunnerDeck")
                .pool_max_idle_per_host(4)
                .pool_idle_timeout(Duration::from_secs(60))
                .timeout(Duration::from_secs(30))
                .build()
                .map_err(err)
        })
        .clone()
}
fn credential() -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN, "github-oauth").map_err(err)
}
fn access_token() -> Result<String> {
    let mut session = SESSION_TOKEN.lock().map_err(err)?;
    session.access_token()
}
impl Session {
    fn access_token(&mut self) -> Result<String> {
        if self.signed_out {
            return Err("Sign in to GitHub in RunnerDeck first".into());
        }
        if self.token.is_none() {
            let saved = match credential()?.get_password() {
                Ok(value) => value,
                Err(keyring::Error::NoEntry) => {
                    return Err("Sign in to GitHub in RunnerDeck first".into())
                }
                Err(e) => {
                    return Err(format!(
                        "Unable to read GitHub sign-in from the system credential store: {e}"
                    ))
                }
            };
            self.token = Some(serde_json::from_str(&saved).unwrap_or(Credentials {
                access_token: saved,
                refresh_token: None,
                expires_at: None,
                client_id: configured_client_id(),
            }));
        }
        let current = self.token.as_mut().unwrap();
        if current.expired() {
            let refresh = current
                .refresh_token
                .as_deref()
                .ok_or("GitHub session expired. Sign in again.")?;
            let data = oauth_post(
                "oauth/access_token",
                &[
                    ("client_id", &current.client_id),
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh),
                ],
            )?;
            let mut next = Credentials::from_response(&data, current.client_id.clone())
                .map_err(|_| "GitHub session expired. Sign in again.")?;
            if next.refresh_token.is_none() {
                next.refresh_token = current.refresh_token.clone();
            }
            next.persist();
            *current = next;
        }
        Ok(current.access_token.clone())
    }
}

/// Multi-request reads stay with their initiating session, even across a re-login.
pub fn reader() -> Result<impl Fn(&str) -> Result<Value> + Sync> {
    let mut session = SESSION_TOKEN.lock().map_err(err)?;
    let token = session.access_token()?;
    let epoch = session.epoch;
    Ok(move |endpoint: &str| {
        let check = || -> Result<()> {
            if SESSION_TOKEN.lock().map_err(err)?.epoch != epoch {
                return Err("GitHub session changed".into());
            }
            Ok(())
        };
        check()?;
        let data = request(Method::GET, endpoint, &token)?;
        check()?;
        Ok(data)
    })
}
#[derive(Debug, Serialize)]
pub struct ApiError {
    pub status: Option<u16>,
    retry_after: Option<u64>,
    message: String,
}
impl From<String> for ApiError {
    fn from(message: String) -> Self {
        Self {
            status: None,
            retry_after: None,
            message,
        }
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(status) = self.status {
            write!(f, "GitHub API ({status}): ")?;
        }
        write!(f, "{}", self.message)?;
        if let Some(seconds) = self.retry_after {
            write!(f, " Try again in {seconds}s.")?;
        }
        Ok(())
    }
}

fn request_with_body(
    method: Method,
    endpoint: &str,
    token: &str,
    body: Option<&Value>,
) -> std::result::Result<Value, ApiError> {
    let request = client()?
        .request(method, format!("https://api.github.com/{endpoint}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(token);
    let request = match body {
        Some(body) => request.json(body),
        None => request,
    };
    let response = request.send().map_err(http_error)?;
    let status = response.status();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|header| header.to_str().ok()?.parse().ok());
    if !status.is_success() {
        let data = response.json::<Value>().unwrap_or_default();
        return Err(ApiError {
            status: Some(status.as_u16()),
            retry_after,
            message: data["message"].as_str().unwrap_or("Request failed").into(),
        });
    }
    response.json().map_err(|e| err(e).into())
}
fn request(method: Method, endpoint: &str, token: &str) -> Result<Value> {
    request_with_body(method, endpoint, token, None).map_err(err)
}
pub fn api(method: Method, endpoint: &str) -> Result<Value> {
    if method == Method::GET {
        return reader()?(endpoint);
    }
    request(method, endpoint, &access_token()?)
}
pub fn add_labels(repo: &str, runner_id: u64, labels: &[&str]) -> Result<Value> {
    request_with_body(
        Method::POST,
        &format!("repos/{repo}/actions/runners/{runner_id}/labels"),
        &access_token()?,
        Some(&serde_json::json!({ "labels": labels })),
    )
    .map_err(err)
}
/// The label becomes one escaped path segment. An empty or dot segment would address
/// the whole label list instead, which GitHub answers by removing every custom label.
fn label_endpoint(repo: &str, runner_id: u64, label: &str) -> Result<String> {
    if label.trim().is_empty() || label == "." || label == ".." {
        return Err("Invalid label".into());
    }
    let mut url = reqwest::Url::parse("https://api.github.com/").map_err(err)?;
    url.path_segments_mut()
        .map_err(|_| "Invalid GitHub address")?
        .push(label);
    Ok(format!(
        "repos/{repo}/actions/runners/{runner_id}/labels/{}",
        url.path().trim_start_matches('/')
    ))
}
pub fn remove_label(repo: &str, runner_id: u64, label: &str) -> Result<Value> {
    api(Method::DELETE, &label_endpoint(repo, runner_id, label)?)
}
/// A file as it is at one commit.
pub fn file(repo: &str, path: &str, commit: &str) -> Result<String> {
    use std::io::Read;
    let mut url = reqwest::Url::parse("https://api.github.com/repos").map_err(err)?;
    url.path_segments_mut()
        .map_err(|_| "Invalid GitHub address")?
        .extend(repo.split('/'))
        .push("contents")
        .extend(path.split('/'));
    url.query_pairs_mut().append_pair("ref", commit);
    let response = client()?
        .get(url)
        .header("Accept", "application/vnd.github.raw+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(access_token()?)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(http_error)?;
    const LIMIT: u64 = 1024 * 1024;
    let mut text = Vec::new();
    response
        .take(LIMIT + 1)
        .read_to_end(&mut text)
        .map_err(err)?;
    if text.len() as u64 > LIMIT {
        return Err("Workflow exceeds the size limit".into());
    }
    String::from_utf8(text).map_err(err)
}
/// Stream the job log. GitHub redirects to storage, which gets no token.
pub fn job_log(repo: &str, job: u64) -> Result<impl std::io::Read> {
    use std::io::Read;
    let response = client()?
        .get(format!(
            "https://api.github.com/repos/{repo}/actions/jobs/{job}/logs"
        ))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(access_token()?)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(http_error)?;
    Ok(response.take(64 * 1024 * 1024))
}
pub fn repositories() -> Result<Vec<String>> {
    let token = access_token()?;
    let mut repositories = Vec::new();
    for page in 1.. {
        let data = request(
            Method::GET,
            &format!("user/repos?affiliation=owner,collaborator,organization_member&sort=full_name&direction=asc&per_page=100&page={page}"),
            &token,
        )?;
        let entries = data
            .as_array()
            .ok_or("Invalid GitHub repositories response")?;
        repositories.extend(entries.iter().filter_map(|repo| {
            if repo["permissions"]["admin"] == true
                && repo["archived"] != true
                && repo["disabled"] != true
            {
                repo["full_name"].as_str().map(str::to_owned)
            } else {
                None
            }
        }));
        if entries.len() < 100 {
            break;
        }
    }
    repositories.sort_by_key(|repo| repo.to_ascii_lowercase());
    repositories.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    Ok(repositories)
}
#[derive(Serialize)]
pub struct LoginError {
    pub offline: bool,
    pub message: String,
}
pub fn login() -> std::result::Result<String, LoginError> {
    let token = access_token().map_err(|message| LoginError {
        offline: false,
        message,
    })?;
    let user = request_with_body(Method::GET, "user", &token, None).map_err(|e| LoginError {
        offline: e.status != Some(401),
        message: e.to_string(),
    })?;
    user["login"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| LoginError {
            offline: true,
            message: "GitHub account response is invalid".into(),
        })
}
pub fn configured_client_id() -> String {
    fs::read_to_string(
        state_dir()
            .map(|p| p.join("oauth-client-id"))
            .unwrap_or_default(),
    )
    .ok()
    .map(|v| v.trim().to_owned())
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| DEFAULT_CLIENT_ID.trim().to_owned())
}
fn oauth_post(endpoint: &str, form: &[(&str, &str)]) -> Result<Value> {
    let response = client()?
        .post(format!("https://github.com/login/{endpoint}"))
        .header("Accept", "application/json")
        .form(form)
        .send()
        .map_err(http_error)?;
    response.json().map_err(err)
}
pub fn begin(client_id: Option<String>) -> Result<DevicePrompt> {
    let id = client_id
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(configured_client_id)
        .trim()
        .to_owned();
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(
            "Enter the public Client ID of a GitHub OAuth app with Device Flow enabled".into(),
        );
    }
    let data = oauth_post("device/code", &[("client_id", &id), ("scope", "repo")])?;
    if let Some(error) = data["error_description"].as_str() {
        return Err(error.into());
    }
    let prompt: DevicePrompt = serde_json::from_value(data.clone()).map_err(|_| {
        format!(
            "GitHub did not return a device code: {}",
            data["error"].as_str().unwrap_or("Invalid response")
        )
    })?;
    if prompt.verification_uri != "https://github.com/login/device" {
        return Err("Invalid GitHub verification URL".into());
    }
    let device_code = data["device_code"]
        .as_str()
        .ok_or("GitHub did not return a device code")?
        .to_owned();
    let interval = Duration::from_secs(prompt.interval.max(1));
    let now = Instant::now();
    *FLOW.lock().map_err(err)? = Some(DeviceFlow {
        client_id: id.clone(),
        device_code,
        expires: now + Duration::from_secs(prompt.expires_in),
        next_poll: now + interval,
        interval,
    });
    let path = state_dir()?;
    fs::create_dir_all(&path).map_err(err)?;
    fs::write(path.join("oauth-client-id"), id).map_err(err)?;
    Ok(prompt)
}
pub fn poll() -> Result<Poll> {
    let mut guard = FLOW.lock().map_err(err)?;
    let Some(flow) = guard.as_mut() else {
        return Ok(Poll::Expired);
    };
    let now = Instant::now();
    if now >= flow.expires {
        *guard = None;
        return Ok(Poll::Expired);
    }
    if now < flow.next_poll {
        return Ok(Poll::Pending {
            interval: flow.next_poll.duration_since(now).as_secs().max(1),
        });
    }
    let data = oauth_post(
        "oauth/access_token",
        &[
            ("client_id", &flow.client_id),
            ("device_code", &flow.device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )?;
    if let Some(token) = data["access_token"].as_str() {
        let login = request(Method::GET, "user", token)?["login"]
            .as_str()
            .ok_or("GitHub did not return an account")?
            .to_owned();
        let credentials = Credentials::from_response(&data, flow.client_id.clone())?;
        let persistent = credentials.persist();
        SESSION_TOKEN.lock().map_err(err)?.connect(credentials);
        *guard = None;
        return Ok(Poll::Connected { login, persistent });
    }
    match data["error"].as_str() {
        Some("authorization_pending") => {}
        Some("slow_down") => flow.interval += Duration::from_secs(5),
        Some("expired_token" | "access_denied") => {
            *guard = None;
            return Ok(Poll::Expired);
        }
        Some(error) => return Err(format!("GitHub authorization failed: {error}")),
        None => return Err("Unexpected GitHub authorization response".into()),
    }
    flow.next_poll = Instant::now() + flow.interval;
    Ok(Poll::Pending {
        interval: flow.interval.as_secs(),
    })
}
pub fn cancel() -> Result<()> {
    *FLOW.lock().map_err(err)? = None;
    Ok(())
}
pub fn sign_out() -> Result<()> {
    let mut flow = FLOW.lock().map_err(err)?;
    *flow = None;
    SESSION_TOKEN
        .lock()
        .map_err(err)?
        .disconnect(|| match credential()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(err(e)),
        })
}

#[test]
fn failed_credential_deletion_does_not_restore_session() {
    let mut session = Session::default();
    let epoch = session.epoch;
    assert!(session
        .disconnect(|| Err("keychain locked".into()))
        .is_err());
    assert_ne!(session.epoch, epoch);
    assert!(session.access_token().unwrap_err().starts_with("Sign in"));
}

#[cfg(test)]
pub fn set_test_token() {
    if let Ok(token) = std::env::var("RUNNERDECK_TEST_TOKEN") {
        use_test_token(token);
    }
}

#[cfg(test)]
pub(crate) fn use_test_token(token: String) {
    SESSION_TOKEN.lock().unwrap().connect(Credentials {
        access_token: token,
        refresh_token: None,
        expires_at: None,
        client_id: String::new(),
    });
}

/// Fetch only numeric asset IDs from RunnerDeck's own public repository.
/// Reqwest removes Authorization on cross-host redirects to GitHub storage.
pub fn release_asset(id: u64, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let response = client()?
        .get(format!(
            "https://api.github.com/repos/{}/releases/assets/{id}",
            super::RELEASE_REPO
        ))
        .header("Accept", "application/octet-stream")
        .timeout(Duration::from_secs(300))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Update download failed: {}", e.without_url()))?;
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err("Invalid update download size".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_stay_one_path_segment() {
        let end = |label| label_endpoint("o/r", 7, label);
        assert_eq!(
            end("gpu a/b?c").unwrap(),
            "repos/o/r/actions/runners/7/labels/gpu%20a%2Fb%3Fc"
        );
        for label in ["", " ", ".", ".."] {
            assert!(end(label).is_err());
        }
    }
}

#[test]
fn access_waits_for_credential_deletion() {
    use std::sync::mpsc::channel;
    let session = Mutex::new(Session::default());
    std::thread::scope(|scope| {
        let (started, ready) = channel();
        let (release, finish) = channel();
        let session = &session;
        scope.spawn(move || {
            session
                .lock()
                .unwrap()
                .disconnect(|| {
                    started.send(()).unwrap();
                    finish.recv().unwrap();
                    Ok(())
                })
                .unwrap()
        });
        ready.recv().unwrap();
        assert!(session.try_lock().is_err());
        release.send(()).unwrap();
        assert!(session.lock().unwrap().access_token().is_err());
    });
}
