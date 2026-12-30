import { analyze } from "./workflowAnalysis";
self.onmessage = ({ data }: MessageEvent<Record<string, string>>) => {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const files: Record<string, string> = {};
  const warnings: string[] = [];
  for (const [name, encoded] of Object.entries(data)) {
    try {
      files[name] = decoder.decode(
        Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0)),
      );
    } catch {
      warnings.push("Could not decode " + name);
    }
  }
  const result = analyze(files);
  self.postMessage({ ...result, warnings: warnings.concat(result.warnings) });
};
