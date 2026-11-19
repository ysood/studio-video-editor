// Which tools the assistant may use.
//
// Every tool the catalogue has is listed here, filed by what it is about, with a switch.
// A tool that is off is not offered to the model and cannot be called by it, so this is
// both what the assistant can do and what it is told it can do. Nothing here talks to
// the model: the list comes from the app's own catalogue.

import { useEffect, useState } from "react";
import type { Area } from "../bindings/Area";
import type { ToolSetting } from "../bindings/ToolSetting";
import { errorMessage, ipc } from "../ipc";
import { Actions, Button, Dialog, Note, Switch } from "../ui";
import "./tool-settings.css";

/** The areas in the order the catalogue lists them, with a name a person would use. */
const AREAS: { area: Area; title: string }[] = [
  { area: "query", title: "Reading the project" },
  { area: "timeline", title: "Timeline" },
  { area: "clip", title: "Clips" },
  { area: "track", title: "Tracks" },
  { area: "sequence", title: "Sequences" },
  { area: "media", title: "Media" },
  { area: "project", title: "Project" },
  { area: "edit", title: "Several edits at once" },
  { area: "history", title: "Undo and redo" },
  { area: "export", title: "Export" },
];

/**
 * What a tool can do that somebody might want to know before switching it on: whether
 * the assistant stops to ask before using it, and whether it reaches the disk.
 */
function flags(a: ToolSetting["tool"]["annotations"]): string {
  const parts: string[] = [];
  if (a.destructive) parts.push("asks first");
  if (a.openWorld) parts.push(a.readOnly ? "reads files" : "writes files");
  return parts.join(" · ");
}

export function ToolSettingsDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [settings, setSettings] = useState<ToolSetting[] | null>(null);
  const [trouble, setTrouble] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    let current = true;
    setTrouble(null);
    void ipc
      .agentToolSettings()
      .then((found) => current && setSettings(found))
      .catch((error) => current && setTrouble(errorMessage(error)));
    return () => {
      current = false;
    };
  }, [open]);

  // The whole list comes back from every change, because switching an area moves
  // every tool in it and the app is the one that knows which.
  const set = (name: string, enabled: boolean) =>
    void ipc
      .agentSetToolEnabled(name, enabled)
      .then(setSettings)
      .catch((error) => setTrouble(errorMessage(error)));

  const on = settings?.filter((s) => s.enabled).length ?? 0;

  return (
    <Dialog open={open} onClose={onClose} title="Assistant tools">
      {trouble && <Note>{trouble}</Note>}
      <div className="tool-settings">
        {AREAS.map(({ area, title }) => {
          const tools = settings?.filter((s) => s.tool.area === area) ?? [];
          if (tools.length === 0) return null;
          const enabled = tools.filter((s) => s.enabled).length;
          return (
            <section key={area} className="tool-area">
              <header className="tool-area-head">
                <Switch
                  checked={enabled > 0}
                  ariaLabel={`${title}: every tool`}
                  onChange={(next) => set(area, next)}
                />
                <h3>{title}</h3>
                <span className="numeric">
                  {enabled} of {tools.length}
                </span>
              </header>
              {tools.map(({ tool, enabled: isOn }) => (
                <label key={tool.name} className="tool-row">
                  <Switch checked={isOn} ariaLabel={tool.title} onChange={(next) => set(tool.name, next)} />
                  <span className="tool-title">{tool.title}</span>
                  {/* What the tool can do that a person might want asked about first. */}
                  <span className="tool-flags">{flags(tool.annotations)}</span>
                </label>
              ))}
            </section>
          );
        })}
      </div>
      <Note>
        {on} tools are on. Each one is described to the assistant on every question, so a shorter list is a sharper
        assistant.
      </Note>
      <Actions align="end">
        <Button variant="solid" onClick={onClose}>
          Done
        </Button>
      </Actions>
    </Dialog>
  );
}
