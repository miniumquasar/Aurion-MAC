import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App";
import { startPlatform } from "./shell/platform";
import "./styles.css";
import "./shell/shell.css";
import "./platform/mac.css";
import "./platform/windows.css";

const root = document.getElementById("root");
if (root === null) {
  throw new Error("The page has no #root element.");
}

startPlatform();

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
