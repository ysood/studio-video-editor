import { open, save } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import type { Encoder } from "../bindings/Encoder";
import type { Quality } from "../bindings/Quality";
import type { VideoCodec } from "../bindings/VideoCodec";
import { ipc } from "../ipc";
import { useDocument, useStatus, useActiveSequence } from "../store";
import { Actions, Button, Dialog, Field, NumberInput, RadioGroup, Select, Switch, Value, type RadioOption, type SelectOption } from "../ui";
import "./export-dialog.css";
import { mediaIdOf } from "../clip";

type Choice = "render" | "copy" | "otio" | "fcp7" | "package";

const CHOICES: RadioOption[] = [
  { value: "render", label: "Video file", detail: "One file to watch, send or deliver." },
  { value: "copy", label: "Copy without re-encoding", detail: "The footage as it is, joined: no loss and very quick. Only for a plain cut with nothing done to its clips; anything else is refused with the reason." },
  { value: "package", label: "Conform package", detail: "A folder with every used file, OTIO, XML and a manifest. Best for handing to a colorist." },
  { value: "fcp7", label: "Timeline for Premiere or Resolve", detail: "FCP7 XML that points at your original files." },
  { value: "otio", label: "OpenTimelineIO", detail: "Interchange for Resolve and pipeline tools." },
];

/** What each format is, in the words somebody choosing between them would use. */
const FORMATS: (SelectOption & { extension: string; lossy: boolean })[] = [
  { value: "h264", label: "H.264 (MP4), plays everywhere", extension: "mp4", lossy: true },
  { value: "hevc", label: "H.265 (MP4), half the size", extension: "mp4", lossy: true },
  { value: "proRes422Hq", label: "ProRes 422 HQ (MOV), for finishing", extension: "mov", lossy: false },
  { value: "proRes422Proxy", label: "ProRes 422 Proxy (MOV), for offline", extension: "mov", lossy: false },
];

const QUALITIES: SelectOption[] = [
  { value: "high", label: "High, for delivery" },
  { value: "standard", label: "Standard, for sharing" },
  { value: "draft", label: "Draft, small and quick" },
  { value: "bitrate", label: "A bitrate, for a spec or a size" },
];

/** A common delivery rate for 1080p, as somewhere to start from. */
const DEFAULT_MBPS = 8;

/** Folder and file names cannot contain path separators or most punctuation. */
function safeName(name: string): string {
  return name.replace(/[/\\:*?"<>|]+/g, "-").trim() || "Untitled";
}

export function ExportDialog({ open: isOpen, onClose }: { open: boolean; onClose: () => void }) {
  const [choice, setChoice] = useState<Choice>("render");
  const [codec, setCodec] = useState<VideoCodec>("h264");
  const [quality, setQuality] = useState<Quality | "bitrate">("high");
  const [mbps, setMbps] = useState(DEFAULT_MBPS);
  const [subtitles, setSubtitles] = useState<string | null>(null);
  const [burn, setBurn] = useState(false);
  const chooseSubtitles = async () => {
    const path = await open({
      multiple: false,
      directory: false,
      title: "Choose a subtitle file",
      filters: [{ name: "Subtitles", extensions: ["srt", "vtt", "ass"] }],
    });
    if (typeof path === "string") setSubtitles(path);
  };
  const [encoder, setEncoder] = useState<Encoder>("software");
  const job = useStatus((s) => s.job);
  const sequence = useActiveSequence();
  const { notify, fail, setJob } = useStatus.getState();

  // Named after the sequence, not the project: every export here is of one sequence, and
  // a project with a rough cut beside a final would otherwise write both to one filename.
  // Premiere and Resolve both default to the timeline's name for the same reason.
  const name = safeName(sequence?.name ?? "Untitled");
  const sequenceId = sequence?.id ?? null;
  const format = FORMATS.find((f) => f.value === codec) ?? FORMATS[0]!;

  const run = async () => {
    if (!sequenceId) return;
    try {
      if (choice === "render") {
        const ext = format.extension;
        const path = await save({ defaultPath: `${name}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] });
        if (!path) return;
        await ipc.renderStart(sequenceId, path, {
          codec,
          // A rate takes the place of a quality, so which preset rides along with
          // it does not matter; high is the default the core would fill in.
          quality: quality === "bitrate" ? "high" : quality,
          videoKbps: format.lossy && quality === "bitrate" ? Math.round(mbps * 1000) : null,
          audioKbps: null,
          keyframeInterval: null,
          subtitles: subtitles ? { path: subtitles, burn } : null,
          // ProRes has no quality to choose and is always made in software; what the
          // switches were left at for another format does not apply to it.
          encoder: format.lossy ? encoder : "software",
          range: null,
          title: null,
          startTimecode: null,
        });
        setJob({ kind: "render", fraction: 0 });
        notify("info", `Rendering ${path}`);
      } else if (choice === "copy") {
        // The same container as the footage, since its streams go out as they are.
        const project = useDocument.getState().snapshot?.project;
        const first = sequence?.tracks.flatMap((t) => (t.kind === "video" ? t.clips : []))[0];
        const media = project?.media.find((m) => m.id === (first && mediaIdOf(first.source)));
        const ext = media?.path.split(".").pop()?.toLowerCase() ?? "mp4";
        const path = await save({ defaultPath: `${name}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] });
        if (!path) return;
        // The save panel has already asked about replacing a file that is there.
        await ipc.paneCallTool("export.copy", { sequence: sequenceId, path, overwrite: true });
        setJob({ kind: "render", fraction: 0 });
        notify("info", `Copying to ${path}`);
      } else if (choice === "otio" || choice === "fcp7") {
        const ext = choice === "otio" ? "otio" : "xml";
        const path = await save({ defaultPath: `${name}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] });
        if (!path) return;
        await ipc.exportInterchange(sequenceId, choice === "otio" ? "otio" : "fcp7Xml", path);
        notify("info", `Exported ${path}`);
      } else {
        const parent = await open({ directory: true, multiple: false, title: "Choose where to create the package" });
        if (typeof parent !== "string") return;
        const folder = `${parent.replace(/\/$/, "")}/${name}_Conform`;
        await ipc.exportPackage(sequenceId, folder);
        setJob({ kind: "package", fraction: 0 });
        notify("info", `Packaging into ${folder}`);
      }
      onClose();
    } catch (error) {
      fail(error);
    }
  };

  return (
    <Dialog open={isOpen} onClose={onClose} title="Export">
      <RadioGroup
        name="export"
        ariaLabel="Export type"
        value={choice}
        options={CHOICES}
        onChange={(value) => setChoice(value as Choice)}
      />
      {choice === "render" && (
        <div className="export-settings">
          <Field label="Format">
            <Select value={codec} options={FORMATS} ariaLabel="Format" onChange={(v) => setCodec(v as VideoCodec)} />
          </Field>
          {format.lossy && (
            <>
              <Field label="Quality">
                <Select value={quality} options={QUALITIES} ariaLabel="Quality" onChange={(v) => setQuality(v as Quality | "bitrate")} />
              </Field>
              {quality === "bitrate" && (
                <Field label="Megabits a second">
                  <NumberInput value={mbps} precision={1} min={0.1} max={200} ariaLabel="Video bitrate in megabits a second" onCommit={setMbps} />
                </Field>
              )}
              <Field label="Hardware encoder">
                <Switch
                  checked={encoder === "hardware"}
                  ariaLabel="Use the hardware encoder: several times faster, somewhat larger files"
                  onChange={(on) => setEncoder(on ? "hardware" : "software")}
                />
              </Field>
            </>
          )}
          <Field label="Subtitles">
            <div className="export-file">
              <Value truncate="start" title={subtitles ?? undefined}>
                {subtitles ?? "None"}
              </Value>
              {subtitles && (
                <Button size="small" onClick={() => setSubtitles(null)}>
                  Remove
                </Button>
              )}
              <Button size="small" onClick={() => void chooseSubtitles()}>
                Choose
              </Button>
            </div>
          </Field>
          {subtitles && (
            <Field label="Burn into picture">
              <Switch
                checked={burn}
                ariaLabel="Draw the subtitles into the picture, rather than carrying them as a track a player can hide"
                onChange={setBurn}
              />
            </Field>
          )}
        </div>
      )}
      {job && (
        <p className="export-busy">
          A {job.kind === "render" ? "render" : "package"} is running ({Math.round(job.fraction * 100)}%).{" "}
          {job.kind === "render" && (
            <Button onClick={() => void ipc.renderCancel()}>Cancel render</Button>
          )}
        </p>
      )}
      <Actions align="end">
        <Button variant="ghost" onClick={onClose}>Close</Button>
        <Button variant="solid" onClick={() => void run()} disabled={job !== null}>
          Export
        </Button>
      </Actions>
    </Dialog>
  );
}
