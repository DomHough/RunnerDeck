import { useVisible } from "./visibility";
import { lazy, Suspense } from "react";
import type { Runner } from "./api";
import type { Theme } from "./theme";

// Load the terminal and its styles only when runner output is visible.
const Terminal = lazy(async () => ({
  default: (await import("./console")).Console,
}));
export function Console(props: { runner: Runner; theme: Theme }) {
  if (!useVisible()) return null;
  return (
    <Suspense fallback={<span role="status">Loading runner output…</span>}>
      <Terminal {...props} />
    </Suspense>
  );
}
