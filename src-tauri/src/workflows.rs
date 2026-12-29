//! Which runner labels a repository's workflows ask for in `runs-on`.
use super::{err, github, repo_parts, Result};
use reqwest::Method;
use serde::Serialize;
use serde_yaml_ng::Value;

const MAX_VARIANTS: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Requirement {
    file: String,
    /// The workflow's name as GitHub shows it on its jobs.
    name: String,
    jobs: Vec<String>,
    /// GitHub only sends the job to a runner that has every one of these.
    labels: Vec<String>,
    /// False when `runs-on` is only decided while the workflow runs.
    known: bool,
}

pub fn requirements(repo: &str) -> Result<Vec<Requirement>> {
    repo_parts(repo)?;
    let listing = match github::api(
        Method::GET,
        &format!("repos/{repo}/contents/.github/workflows"),
    ) {
        Ok(listing) => listing,
        Err(error) if error.starts_with("GitHub API (404") => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let files: Vec<(String, String)> = listing
        .as_array()
        .ok_or("Invalid GitHub workflows response")?
        .iter()
        .filter(|entry| entry["type"] == "file")
        .filter_map(|entry| {
            let name = entry["name"].as_str()?;
            let sha = entry["sha"].as_str()?;
            ((name.ends_with(".yml") || name.ends_with(".yaml"))
                && sha.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| (name.to_owned(), sha.to_owned()))
        })
        .collect();
    let mut all = Vec::new();
    for batch in files.chunks(8) {
        let texts: Vec<Result<String>> = std::thread::scope(|scope| {
            let reads: Vec<_> = batch
                .iter()
                .map(|(_, sha)| scope.spawn(move || github::blob(repo, sha)))
                .collect();
            reads
                .into_iter()
                .map(|read| read.join().unwrap_or(Err("Could not read workflow".into())))
                .collect()
        });
        for ((name, _), text) in batch.iter().zip(texts) {
            all.extend(parse(name, &text?));
        }
    }
    Ok(all)
}

fn parse(file: &str, text: &str) -> Vec<Requirement> {
    // GitHub uses the path for a workflow without a name.
    let path = format!(".github/workflows/{file}");
    let unreadable = || {
        vec![Requirement {
            file: file.into(),
            name: path.clone(),
            jobs: Vec::new(),
            labels: Vec::new(),
            known: false,
        }]
    };
    let Ok(workflow) = serde_yaml_ng::from_str::<Value>(text).map_err(err) else {
        return unreadable();
    };
    let name = workflow
        .get("name")
        .and_then(Value::as_str)
        .map_or(path.clone(), str::to_owned);
    let Some(jobs) = workflow.get("jobs").and_then(Value::as_mapping) else {
        return unreadable();
    };
    let mut found: Vec<Requirement> = Vec::new();
    for (id, job) in jobs {
        // A job that calls a reusable workflow has no runner of its own.
        let (Some(id), Some(runs_on)) = (id.as_str(), job.get("runs-on")) else {
            continue;
        };
        for variant in resolve(runs_on, job, 0) {
            let known = variant.is_some();
            let mut labels: Vec<String> = Vec::new();
            for label in variant.unwrap_or_default() {
                if !label.is_empty() && !labels.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
                    labels.push(label);
                }
            }
            if known && (labels.iter().all(|label| github_hosted(label))) {
                continue;
            }
            let same = found.iter_mut().find(|other| {
                other.known == known
                    && other.labels.len() == labels.len()
                    && labels
                        .iter()
                        .all(|l| other.labels.iter().any(|o| o.eq_ignore_ascii_case(l)))
            });
            match same {
                Some(other) if other.jobs.iter().any(|j| j == id) => {}
                Some(other) => other.jobs.push(id.into()),
                None => found.push(Requirement {
                    file: file.into(),
                    name: name.clone(),
                    jobs: vec![id.into()],
                    labels,
                    known,
                }),
            }
        }
    }
    found
}

/// `ubuntu-latest`, `windows-2025`, `macos-15-intel` and the like are GitHub's own machines.
pub fn github_hosted(label: &str) -> bool {
    let label = label.to_ascii_lowercase();
    ["ubuntu-", "windows-", "macos-"].iter().any(|os| {
        label.strip_prefix(os).is_some_and(|version| {
            version.starts_with(|c: char| c.is_ascii_digit())
                || ["latest", "slim"]
                    .iter()
                    .any(|name| version.split('-').next() == Some(name))
        })
    })
}

/// Every set of labels a `runs-on` value can mean. `None` is one that can't be known from the file.
fn resolve(value: &Value, job: &Value, depth: usize) -> Vec<Option<Vec<String>>> {
    if depth > 8 {
        return vec![None];
    }
    match value {
        Value::String(text) => match expression(text) {
            None if text.contains("${{") => vec![None],
            None => vec![Some(vec![text.trim().to_owned()])],
            Some((before, inner, after)) => {
                let Some(options) = matrix(inner, job) else {
                    return vec![None];
                };
                let whole = before.trim().is_empty() && after.trim().is_empty();
                let mut all = Vec::new();
                for option in options.iter().take(MAX_VARIANTS) {
                    if whole {
                        all.extend(resolve(option, job, depth + 1));
                    } else if let Some(part) = scalar(option) {
                        let text = Value::String(format!("{before}{part}{after}"));
                        all.extend(resolve(&text, job, depth + 1));
                    } else {
                        all.push(None);
                    }
                    if all.len() >= MAX_VARIANTS {
                        break;
                    }
                }
                all
            }
        },
        Value::Sequence(items) => {
            let mut sets: Vec<Option<Vec<String>>> = vec![Some(Vec::new())];
            for item in items {
                let options = resolve(item, job, depth + 1);
                sets = sets
                    .iter()
                    .flat_map(|set| {
                        options.iter().map(move |option| {
                            let mut joined = set.clone()?;
                            joined.extend(option.clone()?);
                            Some(joined)
                        })
                    })
                    .take(MAX_VARIANTS)
                    .collect();
            }
            sets
        }
        // Runner groups belong to organizations, so a repository's runner can't answer for one.
        Value::Mapping(map) if !map.contains_key("group") => map
            .get("labels")
            .map(|labels| resolve(labels, job, depth + 1))
            .unwrap_or_else(|| vec![None]),
        _ => vec![None],
    }
}

fn expression(text: &str) -> Option<(&str, &str, &str)> {
    let (before, rest) = text.split_once("${{")?;
    let (inner, after) = rest.split_once("}}")?;
    Some((before, inner.trim(), after))
}
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
/// The values `matrix.key` (or `matrix.key.field`) can take, including those added by `include`.
fn matrix(expression: &str, job: &Value) -> Option<Vec<Value>> {
    let mut path = expression.strip_prefix("matrix.")?.split('.');
    let key = path.next()?;
    let fields: Vec<&str> = path.collect();
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    if !plain(key) || !fields.iter().all(|field| plain(field)) {
        return None;
    }
    let matrix = job.get("strategy")?.get("matrix")?.as_mapping()?;
    let mut values: Vec<Value> = Vec::new();
    match matrix.get(key) {
        Some(Value::Sequence(items)) => values.extend(items.iter().cloned()),
        Some(_) => return None,
        None => {}
    }
    match matrix.get("include") {
        Some(Value::Sequence(items)) => {
            values.extend(items.iter().filter_map(|item| item.get(key).cloned()))
        }
        Some(_) => return None,
        None => {}
    }
    let values: Vec<Value> = values
        .into_iter()
        .filter_map(|value| {
            fields
                .iter()
                .try_fold(value, |value, field| value.get(field).cloned())
        })
        .collect();
    (!values.is_empty()).then_some(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn needs(text: &str) -> Vec<(Vec<String>, Vec<String>, bool)> {
        parse("ci.yml", text)
            .into_iter()
            .map(|r| (r.jobs, r.labels, r.known))
            .collect()
    }
    fn known(jobs: &[&str], labels: &[&str]) -> (Vec<String>, Vec<String>, bool) {
        let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        (own(jobs), own(labels), true)
    }

    #[test]
    fn lists_self_hosted_jobs_and_skips_github_machines() {
        let text = "
on: push
jobs:
  lint: { runs-on: ubuntu-latest, steps: [] }
  mac: { runs-on: macos-15-intel, steps: [] }
  build: { runs-on: [self-hosted, macOS, xcode-16], steps: [] }
  test: { runs-on: [self-hosted, xcode-16, macos], steps: [] }
  gpu: { runs-on: { labels: gpu }, steps: [] }
  shared: { uses: ./.github/workflows/other.yml }
";
        assert_eq!(
            needs(text),
            [
                known(&["build", "test"], &["self-hosted", "macOS", "xcode-16"]),
                known(&["gpu"], &["gpu"]),
            ]
        );
    }

    #[test]
    fn names_workflows_as_github_does() {
        let job = "jobs:\n  a: { runs-on: mac-mini }\n";
        assert_eq!(parse("ci.yml", &format!("name: CI\n{job}"))[0].name, "CI");
        assert_eq!(parse("ci.yml", job)[0].name, ".github/workflows/ci.yml");
    }

    #[test]
    fn expands_matrix_values() {
        let text = "
jobs:
  build:
    strategy:
      matrix:
        os: [ubuntu-latest, [self-hosted, Linux]]
        include:
          - os: mac-mini
    runs-on: ${{ matrix.os }}
  node:
    strategy: { matrix: { node: [20, 22] } }
    runs-on: [self-hosted, 'node-${{ matrix.node }}']
  nested:
    strategy: { matrix: { target: [{ runner: arm-box }] } }
    runs-on: ${{ matrix.target.runner }}
";
        assert_eq!(
            needs(text),
            [
                known(&["build"], &["self-hosted", "Linux"]),
                known(&["build"], &["mac-mini"]),
                known(&["node"], &["self-hosted", "node-20"]),
                known(&["node"], &["self-hosted", "node-22"]),
                known(&["nested"], &["arm-box"]),
            ]
        );
    }

    #[test]
    fn says_when_the_file_does_not_decide() {
        for runs_on in [
            "${{ inputs.runner }}",
            "${{ matrix.os }}",
            "${{ fromJSON(needs.pick.outputs.labels) }}",
            "{ group: big-machines }",
        ] {
            let text = format!("jobs:\n  a:\n    runs-on: {runs_on}\n");
            assert_eq!(needs(&text), [(vec!["a".to_owned()], vec![], false)]);
        }
        assert!(!needs("jobs: [")[0].2);
    }
}
