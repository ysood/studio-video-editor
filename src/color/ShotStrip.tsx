import { convertFileSrc } from "@tauri-apps/api/core";
import { memo, useEffect, useMemo, useRef } from "react";
import type { Clip } from "../bindings/Clip";
import type { MediaAsset } from "../bindings/MediaAsset";
import type { Sequence } from "../bindings/Sequence";
import type { Snapshot } from "../bindings/Snapshot";
import type { Track } from "../bindings/Track";
import { framesToSeconds, timecode } from "../format";
import { useFilmstrip } from "../panels/filmstrip";
import { useGradedThumb } from "./live";
import { Picture } from "./Picture";
import { Icon, PlainButton } from "../ui";
import { mediaIdOf } from "../clip";

export type Shot = { clip: Clip; track: Track };
export const ordinal = (index: number) => String(index + 1).padStart(2, "0");

/**
 * A video shot's picture: the frame of its media's strip nearest where the shot starts,
 * since the strip is drawn by FFmpeg and reads files the webview cannot. The webview's
 * video element is the fallback where there is no strip.
 */
function ShotVideo({
  media,
  url,
  startSeconds,
  sequenceId,
  clip,
}: {
  media: MediaAsset;
  url: string;
  startSeconds: number;
  sequenceId: string;
  clip: Clip;
}) {
  const strip = useFilmstrip(media, false);
  // The shot as its nodes leave it, so the strip shows the grade the viewer does. Made
  // from the same strip frame, so until it arrives the ungraded frame is in its place.
  const graded = useGradedThumb(
    sequenceId,
    clip.id,
    JSON.stringify([clip.colorNodes, clip.source, media.fingerprint]),
  );
  if (graded) {
    return (
      <Picture
        className="color-shot-graded"
        picture={graded.picture}
        width={graded.width}
        height={graded.height}
      />
    );
  }
  if (strip) {
    const seconds = Number(media.durationUs ?? 0) / 1_000_000;
    const frame =
      seconds > 0 ? Math.min(strip.frames - 1, Math.max(0, Math.floor((startSeconds / seconds) * strip.frames))) : 0;
    return (
      <img
        className="color-shot-strip"
        src={strip.url}
        alt=""
        style={{ "--frames": strip.frames, "--frame": frame } as React.CSSProperties}
      />
    );
  }
  if (strip === undefined) return null;
  return (
    <video
      muted
      playsInline
      preload="metadata"
      // A seek inside the opening frame makes WebKit decode its poster even at source
      // zero. Set here rather than by the strip's lazy loader, which only knows the
      // videos there were when it started, and this one comes after the strip is asked for.
      src={url + "#t=" + startSeconds}
    />
  );
}

export const ShotStrip = memo(function ShotStrip({
  shots,
  sequence,
  snapshot,
  active,
  onChoose,
}: {
  shots: Shot[];
  sequence: Sequence | null;
  snapshot: Snapshot | null;
  active?: string;
  onChoose: (clip: Clip) => void;
}) {
  const strip = useRef<HTMLElement>(null);
  const assets = useMemo(
    () => new Map(snapshot?.project.media.map((m) => [m.id, m])),
    [snapshot?.project.media],
  );
  const offline = useMemo(() => new Set(snapshot?.offlineMedia), [snapshot?.offlineMedia]);

  // Keep video decoders only for the visible portion of a long cut.
  useEffect(() => {
    const root = strip.current;
    if (!root) return;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const { target, isIntersecting } of entries) {
          if (!(target instanceof HTMLVideoElement)) continue;
          if (isIntersecting) {
            const poster = target.dataset.poster!;
            if (target.getAttribute("src") !== poster) target.src = poster;
          } else if (target.hasAttribute("src")) {
            target.removeAttribute("src");
            target.load();
          }
        }
      },
      { root },
    );
    root.querySelectorAll("video").forEach((video) => observer.observe(video));
    return () => observer.disconnect();
  }, [shots, assets, offline]);
  useEffect(() => {
    strip.current
      ?.querySelector('[aria-pressed="true"]')
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active]);

  return (
    <nav ref={strip} className="color-shots" aria-label="Shots in timeline order">
      {sequence &&
        shots.map(({ clip, track }, i) => {
          const mediaId = mediaIdOf(clip.source);
          const media = mediaId ? assets.get(mediaId) : undefined;
          const url = media && !offline.has(media.id) ? convertFileSrc(media.proxy ?? media.path) : null;
          const rate = sequence.format.frameRate;
          return (
            <PlainButton
              key={clip.id}
              className="color-shot"
              aria-label={`Shot ${i + 1}, ${track.name}, ${clip.name}`}
              aria-pressed={active === clip.id}
              onClick={() => onChoose(clip)}
            >
              <span className="color-shot-meta">
                <b>{ordinal(i)}</b>
                {track.name}
                <span>{timecode(clip.start, rate)}</span>
              </span>
              <span className="color-shot-image">
                {!url ? (
                  <Icon name="warning" />
                ) : media?.kind === "image" ? (
                  <img src={url} loading="lazy" alt="" />
                ) : media ? (
                  <ShotVideo
                    media={media}
                    url={url}
                    sequenceId={sequence.id}
                    clip={clip}
                    startSeconds={framesToSeconds(clip.source.sourceStart + 0.5, rate)}
                  />
                ) : null}
              </span>
              <span className="truncate">{clip.name}</span>
            </PlainButton>
          );
        })}
      {!shots.length && <span>No video clips in this sequence</span>}
    </nav>
  );
});
