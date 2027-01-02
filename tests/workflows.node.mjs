import { resolveRelease } from "../.github/release-channel.mjs";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { match, groupRequirements } from "../src/workflow-match.ts";
import { analyze } from "../src/workflowAnalysis.ts";

const linux = ["self-hosted", "Linux", "X64"];
const parse = (text) => analyze({ "ci.yml": "jobs:\n" + text });
test("RunnerDeck CI and releases only target hosted images", () => {
  const result = analyze(
    Object.fromEntries(
      ["ci.yml", "release.yml"].map((file) => [
        file,
        readFileSync(".github/workflows/" + file, "utf8"),
      ]),
    ),
  );
  assert.deepEqual(result.warnings, []);
  assert.equal(result.count, 2);
  assert.equal(result.jobs.length, 12);
  for (const job of result.jobs) {
    assert.ok(job.line > 1);
    if (job.name === "validate") {
      assert.equal(job.reason, "Reusable workflow");
      continue;
    }
    assert.deepEqual(match(job, linux), {
      status: "GitHub-hosted",
      missing: [],
    });
  }
});
test("literal axes, include overrides, exclusions and distinct platform variants", () => {
  const { jobs } = parse(`  build:
    strategy:
      matrix:
        os: [Linux, Windows]
        tool: [docker, cuda]
        exclude:
          - {os: Windows, tool: cuda}
        include:
          - {os: Linux, extra: build}
          - {os: Windows, extra: test}
    runs-on: [self-hosted, "${"${{ matrix.os }}"}", "${"${{ matrix.tool }}"}", "${"${{ matrix.extra }}"}"]`);
  assert.equal(jobs.length, 3);
  assert.deepEqual(
    jobs.map((job) => match(job, linux).missing),
    [["docker", "build"], ["cuda", "build"], []],
  );
  assert.equal(
    match(jobs[0], [...linux, "Docker", "BUILD"]).status,
    "Labels match",
  );
  assert.equal(match(jobs[0]).missing.length, 0);
});
test("groups, unknown selectors, unsupported labels and reusable calls give no additions", () => {
  const { jobs } = parse(`  a:
    runs-on: {group: production, labels: [self-hosted, deploy]}
  b:
    runs-on: custom-only
  c:
    runs-on: [self-hosted, "not,valid"]
  d:
    uses: ./.github/workflows/other.yml
  e:
    runs-on: [self-hosted, "${"${{ inputs.target }}"}"]
  f:
    runs-on: [self-hosted, ARM64, gpu]
  g:
    runs-on: [self-hosted, ubuntu-latest]`);
  assert.equal(jobs.length, 7);
  for (const job of jobs) assert.deepEqual(match(job, linux).missing, []);
  assert.equal(jobs[0].group, "production");
  assert.equal(match(jobs[1], ["custom-only"]).status, "Labels match");
});
test("mixed include-only matrix and partial scans", () => {
  const result = analyze({
    "bad.yml": "jobs: [",
    "ok.yaml": `jobs:
  test:
    strategy:
      matrix:
        include:
          - runner: ubuntu-latest
          - runner: self-hosted
    runs-on: "${"${{ matrix.runner }}"}"`,
  });
  assert.equal(result.warnings.length, 1);
  assert.deepEqual(
    result.jobs.map((job) => match(job, linux).status),
    ["GitHub-hosted", "Labels match"],
  );
});
test("limit expansion before materializing large products", () => {
  const axis = JSON.stringify(Array.from({ length: 20 }, (_, i) => i));
  const { jobs } = parse(
    "  a:\n    strategy:\n      matrix:\n        a: " +
      axis +
      "\n        b: " +
      axis +
      "\n    runs-on: [self-hosted, gpu]",
  );
  assert.equal(jobs.length, 1);
  assert.match(jobs[0].reason, /Unresolved/);
});
test("workflow summaries preserve names and group equivalent selectors", () => {
  const report = analyze({
    "ci.yml":
      "name: Build\njobs:\n  a: { runs-on: [self-hosted, X64] }\n  b: { runs-on: [x64, self-hosted] }\n  c: { runs-on: ubuntu-slim }\n  d: { uses: x }\n  e: { runs-on: { group: private } }\n",
  });
  assert.deepEqual(groupRequirements(report), [
    {
      file: "ci.yml",
      name: "Build",
      labels: ["self-hosted", "X64"],
      jobs: ["a", "b"],
      known: true,
    },
    { file: "ci.yml", name: "Build", labels: [], jobs: ["e"], known: false },
  ]);
});
test("array-valued matrix targets and nested selectors retain their pairs", () => {
  const report = parse(
    "  a:\n    strategy:\n      matrix:\n        os: [ubuntu-latest, [self-hosted, Linux]]\n        include: [{os: mac-mini}]\n    runs-on: \x24{{ matrix.os }}\n  b:\n    strategy: {matrix: {target: [{runner: arm-box}]}}\n    runs-on: \x24{{ matrix.target.runner }}",
  );
  assert.deepEqual(
    groupRequirements(report).map((r) => r.labels),
    [["self-hosted", "Linux"], ["mac-mini"], ["arm-box"]],
  );
  assert.equal(groupRequirements(report)[0].name, ".github/workflows/ci.yml");
});

test("ordinary main merges publish the exact merge commit as a dev prerelease", () => {
  const env = {
    GITHUB_EVENT_NAME: "push",
    GITHUB_SHA: "merged",
    GITHUB_RUN_NUMBER: "26",
  };
  const pr = {
    merged_at: "2027-01-02",
    merge_commit_sha: "merged",
    head: { ref: "feat/runners" },
    base: { ref: "main" },
  };
  const choose = (...prs) => resolveRelease(env, "1.1.0", () => prs);
  assert.deepEqual(choose(pr), {
    channel: "dev",
    sha: "merged",
    tag: "v1.1.1-dev.26",
  });
  assert.equal(choose(), null);
  assert.equal(choose({ ...pr, merged_at: null }), null);
  assert.equal(choose({ ...pr, merge_commit_sha: "elsewhere" }), null);
  assert.equal(choose({ ...pr, base: { ref: "other" } }), null);
  for (const ref of [
    "release-please--branches--main--components--runnerdeck",
    "release",
    "release/1.2",
    "release-1.2",
  ]) {
    assert.equal(choose({ ...pr, head: { ref } }), null);
  }
});

test("stable drafts take priority and manual development builds stay opt-in", () => {
  const env = {
    GITHUB_EVENT_NAME: "workflow_dispatch",
    GITHUB_SHA: "manual",
    GITHUB_RUN_NUMBER: "27",
  };
  assert.equal(resolveRelease(env, "1.1.0"), null);
  assert.deepEqual(resolveRelease({ ...env, PRERELEASE: "true" }, "1.1.0"), {
    channel: "dev",
    sha: "manual",
    tag: "v1.1.1-dev.27",
  });
  assert.deepEqual(
    resolveRelease(
      {
        ...env,
        GITHUB_EVENT_NAME: "push",
        RELEASE_CREATED: "true",
        RELEASE_SHA: "stable",
        RELEASE_TAG: "v1.2.0",
      },
      "1.2.0",
    ),
    { channel: "prod", sha: "stable", tag: "v1.2.0" },
  );
});

test("workflow anchors can share filters, conditions and targets within bounded expansion", () => {
  const result = analyze({
    "engine.yml": `on:
  push: {paths-ignore: &docs ["docs/**"]}
  pull_request: {paths-ignore: *docs}
jobs:
  test:
    runs-on: &machine [self-hosted, macOS]
    steps:
      - if: &full github.event_name != 'pull_request'
        run: test
      - if: *full
        run: check
  build:
    runs-on: *machine`,
  });
  assert.deepEqual(result.warnings, []);
  assert.deepEqual(
    result.jobs.map((job) => job.labels),
    [
      ["self-hosted", "macOS"],
      ["self-hosted", "macOS"],
    ],
  );
  assert.equal(parse("  test: {runs-on: *missing}").count, 0);
  assert.equal(
    parse(`  test:
    runs-on: self-hosted
    steps: [&a [a], &b [${Array(20).fill("*a").join(",")}], [${Array(20).fill("*b").join(",")}]]`)
      .count,
    0,
  );
});
