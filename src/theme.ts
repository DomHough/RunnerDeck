import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

export type Theme = "light" | "dark";
export type ThemeChoice = "system" | Theme;
const KEY = "theme";
const system = window.matchMedia("(prefers-color-scheme: light)");
const saved = (): ThemeChoice => {
  const value = localStorage.getItem(KEY);
  return value === "light" || value === "dark" ? value : "system";
};
const resolve = (choice: ThemeChoice): Theme =>
  choice === "system" ? (system.matches ? "light" : "dark") : choice;
const apply = (choice: ThemeChoice) => {
  document.documentElement.dataset.theme = resolve(choice);
};
// Before the first paint, so the window never flashes the other theme.
apply(saved());

export function useTheme() {
  const [choice, setChoice] = useState(saved);
  const [theme, setTheme] = useState(() => resolve(choice));
  useEffect(() => {
    const update = () => {
      apply(choice);
      setTheme(resolve(choice));
    };
    update();
    // Keeps the title bar in step with the page.
    Promise.resolve()
      .then(() =>
        getCurrentWindow().setTheme(choice === "system" ? null : choice),
      )
      .catch(() => {});
    system.addEventListener("change", update);
    return () => system.removeEventListener("change", update);
  }, [choice]);
  return {
    choice,
    theme,
    choose: (next: ThemeChoice) => {
      localStorage.setItem(KEY, next);
      setChoice(next);
    },
  };
}
