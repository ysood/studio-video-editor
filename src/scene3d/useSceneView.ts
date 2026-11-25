import { useEffect, useRef, useState, type RefObject } from "react";
import { SceneView } from "./SceneView";

/**
 * A `SceneView` made inside the element `ref` is put on, and thrown away with it. The
 * view is state and not a ref so that what is waiting for it (loading a scene into it)
 * runs once it exists.
 *
 * React's strict mode runs an effect, undoes it and runs it again in development. The
 * view is made in the effect and disposed in its undo, so the first one's frame is
 * removed before the second is made and a page never has two.
 */
export function useSceneView(): { ref: RefObject<HTMLDivElement | null>; view: SceneView | null } {
  const ref = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<SceneView | null>(null);
  useEffect(() => {
    const container = ref.current;
    if (!container) return;
    const made = new SceneView(container);
    setView(made);
    return () => {
      made.dispose();
      setView(null);
    };
  }, []);
  return { ref, view };
}
