import "@fontsource-variable/spline-sans";
import "@fontsource-variable/spline-sans-mono";
import "./tokens.css";
import "./ui.css";
import "./app.css";
import { createRoot } from "react-dom/client";
import { App } from "./app";

createRoot(document.getElementById("root")!).render(<App />);
