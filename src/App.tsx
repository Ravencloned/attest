import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import Popup from "./components/Popup";
import Settings from "./components/Settings";

/**
 * A single frontend bundle serves two windows: the cursor popup and the
 * settings window. We pick which UI to render from the window label.
 */
export default function App() {
  const [label, setLabel] = useState<string | null>(null);

  useEffect(() => {
    try {
      setLabel(getCurrentWindow().label);
    } catch {
      // Running outside Tauri (e.g. plain `vite`) — default to the popup.
      setLabel("popup");
    }
  }, []);

  if (label === null) return null;
  if (label === "settings") return <Settings />;
  return <Popup />;
}
