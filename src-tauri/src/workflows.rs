//! Which runner labels a repository's workflows ask for in `runs-on`.
use super::{err, github, repo_parts, Result};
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
    let listing = match github::get(&format!("repos/{repo}/contents/.github/workflows")) {
        Ok(listing) => listing,
        Err(error) if error.status == Some(404) => return Ok(Vec::new()),
        Err(error) => return Err(err(error)),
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

/// Whether a workflow could need a self-hosted runner. `read` gets a workflow it calls from the
/// same repository. In doubt it does.
pub fn may_need_own_runner(
    path: &str,
    read: &mut dyn FnMut(&str) -> Option<String>,
    depth: usize,
) -> bool {
    let Some(text) = read(path) else {
        return true;
    };
    if !parse("", &text).is_empty() {
        return true;
    }
    let Ok(workflow) = serde_yaml_ng::from_str::<Value>(&text) else {
        return true;
    };
    let jobs = workflow.get("jobs").and_then(Value::as_mapping);
    jobs.into_iter()
        .flat_map(|jobs| jobs.values())
        .filter_map(|job| job.get("uses").and_then(Value::as_str))
        .any(|call| match call.strip_prefix("./") {
            // GitHub allows ten levels. That deep, assuming it does costs nothing.
            Some(path) if depth < 4 => may_need_own_runner(path, read, depth + 1),
            _ => true,
        })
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
        for variant in variants(runs_on, job) {
            let known = variant.is_some();
            let mut labels: Vec<String> = Vec::new();
            for label in variant.unwrap_or_default() {
                if !label.is_empty() && !labels.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
                    labels.push(label);
                }
            }
            if known && hosted_only(&labels) {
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

/// Never discard an explicit self-hosted job just because a custom label
/// resembles a hosted image name.
pub fn hosted_only(labels: &[String]) -> bool {
    !labels.is_empty() && labels.iter().all(|label| github_hosted(label))
}

type Row = serde_yaml_ng::Mapping;

fn variants(runs_on: &Value, job: &Value) -> Vec<Option<Vec<String>>> {
    let Some(matrix) = job.get("strategy").and_then(|s| s.get("matrix")) else {
        return vec![resolve(runs_on, &Row::new(), 0)];
    };
    let Some(rows) = matrix.as_mapping().and_then(expand) else {
        // A static label can still be known when the matrix is dynamic.
        return vec![resolve(runs_on, &Row::new(), 0)];
    };
    rows.iter().map(|row| resolve(runs_on, row, 0)).collect()
}

/// Build original combinations first. An include may augment multiple original
/// rows, but standalone includes must never be merged with subsequent ones.
fn expand(matrix: &Row) -> Option<Vec<Row>> {
    let mut rows = vec![Row::new()];
    let mut axes = Vec::new();
    for (key, values) in matrix {
        if matches!(key.as_str()?, "include" | "exclude") {
            continue;
        }
        let values = values.as_sequence()?;
        if rows.len().checked_mul(values.len())? > MAX_VARIANTS {
            return None;
        }
        axes.push(key);
        let mut next = Vec::new();
        for row in rows {
            for value in values {
                let mut item = row.clone();
                item.insert(key.clone(), value.clone());
                next.push(item);
            }
        }
        rows = next;
    }
    if axes.is_empty() {
        rows.clear()
    }
    if let Some(excludes) = matrix.get("exclude") {
        for exclude in excludes.as_sequence()? {
            let pattern = exclude.as_mapping()?;
            rows.retain(|row| !pattern.iter().all(|(k, v)| row.get(k) == Some(v)));
        }
    }
    let originals = rows.len();
    if let Some(includes) = matrix.get("include") {
        for include in includes.as_sequence()? {
            let additions = include.as_mapping()?;
            let mut matched = false;
            for row in &mut rows[..originals] {
                if axes.iter().any(|key| {
                    additions
                        .get(*key)
                        .is_some_and(|v| row.get(*key) != Some(v))
                }) {
                    continue;
                }
                for (k, v) in additions {
                    row.insert(k.clone(), v.clone());
                }
                matched = true;
            }
            if !matched {
                rows.push(additions.clone());
            }
            if rows.len() > MAX_VARIANTS {
                return None;
            }
        }
    }
    Some(rows)
}

fn resolve(value: &Value, row: &Row, depth: usize) -> Option<Vec<String>> {
    if depth > 8 {
        return None;
    }
    match value {
        Value::String(text) if !text.contains("${{") => Some(vec![text.trim().to_owned()]),
        Value::String(text) => {
            let (before, inner, after) = expression(text)?;
            let mut path = inner.strip_prefix("matrix.")?.split('.');
            let mut part = row.get(path.next()?)?;
            for field in path {
                part = part.get(field)?;
            }
            if before.trim().is_empty() && after.trim().is_empty() {
                return resolve(part, row, depth + 1);
            }
            let label = format!("{before}{}{after}", scalar(part)?);
            resolve(&Value::String(label), row, depth + 1)
        }
        Value::Sequence(items) => {
            let mut result = Vec::new();
            for item in items {
                result.extend(resolve(item, row, depth + 1)?);
            }
            Some(result)
        }
        Value::Mapping(map) if !map.contains_key("group") => {
            resolve(map.get("labels")?, row, depth + 1)
        }
        _ => None,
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
    fn tells_which_workflows_can_need_a_runner() {
        let needs = |jobs: &str| {
            let mut read = |path: &str| match path {
                "main.yml" => Some(format!("jobs:\n  {jobs}\n")),
                "hosted.yml" => Some("jobs: { a: { runs-on: ubuntu-latest } }".to_owned()),
                "own.yml" => Some("jobs: { a: { runs-on: self-hosted } }".to_owned()),
                _ => None,
            };
            may_need_own_runner("main.yml", &mut read, 0)
        };
        for hosted in ["a: { runs-on: ubuntu-latest }", "a: { uses: ./hosted.yml }"] {
            assert!(!needs(hosted), "{hosted}");
        }
        for own in [
            "a: { runs-on: ubuntu-latest }\n  b: { runs-on: self-hosted }",
            "a: { runs-on: '${{ inputs.where }}' }",
            "a: { uses: ./own.yml }",
            "a: { uses: ./gone.yml }",
            "a: { uses: ./main.yml }",
            "a: { uses: other/repo/.github/workflows/build.yml@v1 }",
        ] {
            assert!(needs(own), "{own}");
        }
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

    #[test]
    fn matrix_fields_keep_their_original_pairs() {
        let text = r#"jobs:
  build:
    strategy:
      matrix:
        include:
          - { os: Linux, cpu: X64 }
          - { os: macOS, cpu: ARM64 }
    runs-on: [self-hosted, "${{ matrix.os }}", "${{ matrix.cpu }}"]"#;
        assert_eq!(
            needs(text),
            [
                known(&["build"], &["self-hosted", "Linux", "X64"]),
                known(&["build"], &["self-hosted", "macOS", "ARM64"])
            ]
        );
    }

    #[test]
    fn removes_excluded_rows_before_adding_extra_fields() {
        let text = r#"jobs:
  test:
    strategy:
      matrix:
        os: [macOS, Linux]
        cpu: [ARM64, X64]
        exclude: [{os: macOS, cpu: X64}]
        include: [{tool: build}]
    runs-on: [self-hosted, "${{ matrix.os }}", "${{ matrix.cpu }}", "${{ matrix.tool }}"]"#;
        let rows = needs(text);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|(_, labels, known)| *known
            && labels[3] == "build"
            && !(labels[1] == "macOS" && labels[2] == "X64")));
        assert!(!hosted_only(&[
            "self-hosted".into(),
            "ubuntu-24-build".into()
        ]));
    }
}
