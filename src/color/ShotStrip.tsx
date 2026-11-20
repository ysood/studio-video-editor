import { convertFileSrc } from "@tauri-apps/api/core";
import { memo, useEffect, useMemo, useRef } from "react";
import type { Clip } from "../bindings/Clip";
import type { Sequence } from "../bindings/Sequence";
import type { Snapshot } from "../bindings/Snapshot";
import type { Track } from "../bindings/Track";
import { framesToSeconds, timecode } from "../format";
import { Icon, PlainButton } from "../ui";

export type Shot = { clip: Clip; track: Track };
export const ordinal = (index: number) => String(index + 1).padStart(2, "0");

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
          const media = assets.get(clip.source.mediaId);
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
                ) : (
                  <video
                    muted
                    playsInline
                    preload="metadata"
                    // A seek inside the opening frame makes WebKit decode its poster even at source zero.
                    data-poster={url + "#t=" + framesToSeconds(clip.source.sourceStart + 0.5, rate)}
                  />
                )}
              </span>
              <span className="truncate">{clip.name}</span>
            </PlainButton>
          );
        })}
      {!shots.length && <span>No video clips in this sequence</span>}
    </nav>
  );
});
