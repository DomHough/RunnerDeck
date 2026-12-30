use super::*;
use reqwest::Url;

#[derive(Serialize)]
pub struct Sources {
    branch: String,
    sha: String,
    files: BTreeMap<String, String>,
    warnings: Vec<String>,
}

fn encode(part: &str) -> String {
    let mut url = Url::parse("https://github.com/").unwrap();
    url.path_segments_mut().unwrap().push(part);
    url.path()[1..]
        .replace('#', "%23")
        .replace('?', "%3F")
        .to_owned()
}

fn scan(
    repo: &str,
    known: Option<String>,
    get: impl Fn(&str) -> Result<Value> + Sync,
) -> Result<Sources> {
    repo_parts(repo)?;
    let root = format!("repos/{repo}");
    let branch = get(&root)?["default_branch"]
        .as_str()
        .ok_or("No default branch")?
        .to_owned();
    let commit = get(&format!("{root}/commits/{}", encode(&branch)))?;
    let sha = commit["sha"]
        .as_str()
        .filter(|s| valid_sha(s))
        .ok_or("No default branch commit")?
        .to_owned();
    let mut sources = Sources {
        branch,
        sha: sha.clone(),
        files: BTreeMap::new(),
        warnings: vec![],
    };
    if known.as_ref() == Some(&sha) {
        return Ok(sources);
    }
    let path = format!("{root}/contents/.github/workflows");
    let listing = match get(&format!("{path}?ref={sha}")) {
        Ok(listing) => listing,
        Err(e) if e.starts_with("GitHub API (404") => {
            // A missing directory and denied access can both return 404.
            // Only report zero workflows when a complete tree confirms it.
            let mut tree_sha = commit["commit"]["tree"]["sha"]
                .as_str()
                .filter(|s| valid_sha(s))
                .ok_or_else(|| e.clone())?
                .to_owned();
            for component in [".github", "workflows"] {
                let tree = get(&format!("{root}/git/trees/{tree_sha}"))?;
                if tree["truncated"] != false {
                    return Err(e);
                }
                let entries = tree["tree"].as_array().ok_or_else(|| e.clone())?;
                let Some(entry) = entries.iter().find(|item| item["path"] == component) else {
                    return Ok(sources);
                };
                tree_sha = entry["sha"]
                    .as_str()
                    .filter(|s| valid_sha(s))
                    .ok_or_else(|| e.clone())?
                    .to_owned();
            }
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    let entries = listing.as_array().ok_or("Invalid workflow directory")?;
    let mut remaining = 2_000_000;
    if entries.len() >= 1000 {
        sources
            .warnings
            .push("Directory listing may be incomplete".into());
    }
    let mut pending = Vec::new();
    for file in entries {
        let name = file["name"].as_str().ok_or("Missing workflow filename")?;
        if !name.ends_with(".yml") && !name.ends_with(".yaml") {
            continue;
        }
        if pending.len() + sources.warnings.len() >= 50 {
            sources.warnings.push("Scan limited to 50 files".into());
            break;
        }
        let size = file["size"].as_u64().unwrap_or(u64::MAX);
        if file["type"] != "file"
            || name.contains(['/', '\\'])
            || size > 256_000
            || size > remaining
        {
            sources
                .warnings
                .push(format!("{name} skipped (size or type limit)"));
            continue;
        }
        remaining -= size;
        pending.push((name, file, format!("{path}/{}?ref={sha}", encode(name))));
    }
    let get = &get;
    'scan: for batch in pending.chunks(4) {
        let results = thread::scope(|scope| {
            let calls: Vec<_> = batch
                .iter()
                .map(|(_, _, url)| scope.spawn(move || get(url)))
                .collect();
            calls
                .into_iter()
                .map(|call| {
                    call.join()
                        .unwrap_or_else(|_| Err("Could not read workflow".into()))
                })
                .collect::<Vec<_>>()
        });
        for (&(name, file, _), result) in batch.iter().zip(results) {
            match result {
                Ok(data) if data["encoding"] == "base64" && data["sha"] == file["sha"] => {
                    if let Some(content) = data["content"].as_str().filter(|s| s.len() <= 360_000) {
                        sources.files.insert(name.into(), content.into());
                        continue;
                    }
                    sources.warnings.push(format!("Invalid content in {name}"));
                }
                Ok(_) => sources.warnings.push(format!("Unsupported file {name}")),
                Err(e) => {
                    sources
                        .warnings
                        .push(format!("Scan stopped at {name} — {e}"));
                    break 'scan;
                }
            }
        }
    }
    Ok(sources)
}

fn valid_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[tauri::command]
pub async fn workflow_sources(repo: String, known: Option<String>) -> Result<Sources> {
    tauri::async_runtime::spawn_blocking(move || scan(&repo, known, github::reader()?))
        .await
        .map_err(err)?
}

#[tauri::command]
pub fn open_workflow(repo: String, sha: String, file: String, line: u32) -> Result<()> {
    repo_parts(&repo)?;
    if !valid_sha(&sha)
        || file.contains(['/', '\\'])
        || !(file.ends_with(".yml") || file.ends_with(".yaml"))
    {
        return Err("Invalid workflow source".into());
    }
    platform::open_url(&format!(
        "https://github.com/{repo}/blob/{sha}/.github/workflows/{}#L{line}",
        encode(&file)
    ))
}

#[tauri::command]
pub async fn recent_jobs(repo: String) -> Result<Vec<Value>> {
    tauri::async_runtime::spawn_blocking(move || {
        repo_parts(&repo)?;
        let get = github::reader()?;
        let root = format!("repos/{repo}/actions/runs");
        let runs = get(&format!("{root}?per_page=3"))?;
        let mut output = vec![];
        for run in runs["workflow_runs"]
            .as_array()
            .ok_or("Invalid runs")?
            .iter()
            .take(3)
        {
            let id = run["id"].as_u64().ok_or("Missing run ID")?;
            let jobs = get(&format!("{root}/{id}/jobs?per_page=100"))?;
            for job in jobs["jobs"].as_array().ok_or("Invalid jobs")? {
                output.push(serde_json::json!({
                    "run": id.to_string(),
                    "name": job["name"],
                    "labels": job["labels"],
                    "date": run["created_at"],
                    "branch": run["head_branch"]
                }));
            }
        }
        Ok(output)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn open_run(repo: String, run: String) -> Result<()> {
    repo_parts(&repo)?;
    let id = run.parse::<u64>().map_err(err)?;
    platform::open_url(&format!("https://github.com/{repo}/actions/runs/{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const SHA: &str = "1234567890123456789012345678901234567890";
    fn head(url: &str) -> Result<Value> {
        match url {
            "repos/a/b" => Ok(json!({"default_branch":"dev/test"})),
            "repos/a/b/commits/dev%2Ftest" => Ok(json!({"sha":SHA,"commit":{"tree":{"sha":SHA}}})),
            _ => panic!("Unexpected request {url}"),
        }
    }
    #[test]
    fn pinned_scan_and_cache() {
        let cached = scan("a/b", Some(SHA.into()), head).unwrap();
        assert!(cached.files.is_empty());
        let result = scan("a/b", None, |url| {
            if !url.contains("/contents/") {
                return head(url);
            }
            assert!(url.ends_with(&format!("?ref={SHA}")));
            if url.contains("test%20file.yml") {
                return Ok(json!({"encoding":"base64","sha":"blob","content":"YQ=="}));
            }
            Ok(
                json!([{"name":"test file.yml","type":"file","size":1,"sha":"blob"},
                     {"name":"large.yaml","type":"file","size":500000}]),
            )
        })
        .unwrap();
        assert_eq!(result.files["test file.yml"], "YQ==");
        assert_eq!(result.warnings.len(), 1);
    }
    #[test]
    fn missing_workflows_require_confirmation() {
        for truncated in [false, true] {
            let result = scan("a/b", None, |url| {
                if url.contains("/contents/") {
                    return Err("GitHub API (404 Not Found)".into());
                }
                if url.contains("/git/trees/") {
                    return Ok(json!({"truncated":truncated,"tree":[]}));
                }
                head(url)
            });
            assert_eq!(result.is_err(), truncated);
        }
    }
}
