import { StrictMode, Suspense, lazy } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";

const App = lazy(() => import("./App"));
const MiniApp = lazy(() => import("./mini/MiniApp"));

const params =
  typeof window !== "undefined" ? new URLSearchParams(window.location.search) : null;
const isMini = params?.get("mode") === "mini";

if (isMini && typeof document !== "undefined") {
  const el = document.documentElement;
  el.classList.remove("dark");
  el.classList.add("mini-mode");
  if (params?.get("vibrancy") === "macos") {
    el.classList.add("mini-vibrancy");
  }
  const forcedTheme = params?.get("theme");
  if (forcedTheme === "light" || forcedTheme === "dark") {
    el.setAttribute("data-mini-theme", forcedTheme);
  }
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Suspense
      fallback={
        <div
          className={isMini ? "h-screen w-screen bg-transparent" : "h-screen w-screen bg-[#0d0f13]"}
        />
      }
    >
      {isMini ? <MiniApp /> : <App />}
    </Suspense>
  </StrictMode>,
);
