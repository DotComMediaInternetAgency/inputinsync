import { useEffect, useState } from "react";

type Edge = "left" | "right" | "top" | "bottom";

declare global {
  interface Window {
    __warp?: (edge: Edge, entering: boolean, label: string | null) => void;
  }
}

/** The portal drawn where the pointer leaves or arrives. */
export default function Warp() {
  const [effect, setEffect] = useState<{ edge: Edge; entering: boolean; label: string | null; run: number } | null>(null);

  useEffect(() => {
    document.body.classList.add("warp-body");
    window.__warp = (edge, entering, label) =>
      setEffect((last) => ({ edge, entering, label, run: (last?.run ?? 0) + 1 }));
    return () => {
      delete window.__warp;
    };
  }, []);

  if (!effect) return null;
  return (
    <div
      key={effect.run}
      aria-hidden={effect.label ? undefined : true}
      role={effect.label ? "status" : undefined}
      className={`warp warp-${effect.edge} ${effect.entering ? "warp-in" : "warp-out"}`}
    >
      <span className="warp-ring" />
      <span className="warp-ring" />
      <span className="warp-ring" />
      {effect.label && <span className="warp-label">{effect.label}</span>}
    </div>
  );
}
