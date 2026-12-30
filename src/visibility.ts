import { useSyncExternalStore } from "react";

function subscribe(refresh: () => void) {
  document.addEventListener("visibilitychange", refresh);
  return () => document.removeEventListener("visibilitychange", refresh);
}
const visible = () => !document.hidden;
export const useVisible = () => useSyncExternalStore(subscribe, visible);
