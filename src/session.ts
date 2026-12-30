import { createContext, useContext } from "react";
import type { Report } from "./workflow-scan";

export function createSession(login: string) {
  return {
    login,
    history: new Map<string, string>(),
    workflows: new Map<string, Report>(),
    scans: new Map<string, Promise<Report>>(),
  };
}
export type AccountSession = ReturnType<typeof createSession>;
export const Session = createContext<AccountSession | null>(null);
export function useSession() {
  const session = useContext(Session);
  if (!session) throw new Error("Missing account session");
  return session;
}
