import { StrictMode, Suspense, lazy } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";

const App = lazy(() => import("./App"));
const MiniApp = lazy(() => import("./mini/MiniApp"));

const isMini =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).get("mode") === "mini";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Suspense fallback={<div className="h-screen w-screen bg-[#0d0f13]" />}>
      {isMini ? <MiniApp /> : <App />}
    </Suspense>
  </StrictMode>,
);
