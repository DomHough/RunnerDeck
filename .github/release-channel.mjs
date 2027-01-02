import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export function resolveRelease(env, version, mergedPulls) {
  if (env.RELEASE_CREATED === "true") {
    return { tag: env.RELEASE_TAG, channel: "prod", sha: env.RELEASE_SHA };
  }

  if (env.GITHUB_EVENT_NAME === "push") {
    const pr = mergedPulls().find(
      (p) =>
        p.merged_at &&
        p.base.ref === "main" &&
        p.merge_commit_sha === env.GITHUB_SHA,
    );
    if (!pr || /^release(?:$|[-/])/i.test(pr.head.ref)) return null;
  } else if (
    env.GITHUB_EVENT_NAME !== "workflow_dispatch" ||
    env.PRERELEASE !== "true"
  ) {
    return null;
  }

  const [major, minor, patch] = version.split(".").map(Number);
  return {
    tag: `v${major}.${minor}.${patch + 1}-dev.${env.GITHUB_RUN_NUMBER}`,
    channel: "dev",
    sha: env.GITHUB_SHA,
  };
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  const env = process.env;
  const { version } = JSON.parse(readFileSync("package.json", "utf8"));
  const release = resolveRelease(env, version, () =>
    JSON.parse(
      execFileSync(
        "gh",
        [
          "api",
          `repos/${env.GITHUB_REPOSITORY}/commits/${env.GITHUB_SHA}/pulls`,
        ],
        { encoding: "utf8" },
      ),
    ),
  );
  if (release) {
    for (const [key, value] of Object.entries(release)) {
      appendFileSync(env.GITHUB_OUTPUT, `${key}=${value}\n`);
    }
  } else {
    console.log("No release requested for this commit.");
  }
}
