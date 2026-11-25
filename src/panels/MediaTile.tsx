import { convertFileSrc } from "@tauri-apps/api/core";
import { useRef } from "react";
import type { MediaAsset } from "../bindings/MediaAsset";
import { formatDuration } from "../format";
import { BinTile } from "./BinTile";
import { useFilmstrip } from "./filmstrip";
import { Icon, type MenuEntry } from "../ui";

/** Poster frame position, a little in so fades from black still show picture. */
const POSTER_SECONDS = 0.5;

interface MediaTileProps {
  media: MediaAsset;
  selected: boolean;
  offline: boolean;
  onSelect: () => void;
  onPlace: () => void;
  onDragStart: (event: React.DragEvent) => void;
  onDragEnd: () => void;
  /** Right-click menu; opening it selects the tile. */
  menu: MenuEntry[];
}

/**
 * A file in the bin. Video tiles scrub as the pointer moves across them, with a line
 * marking where in the clip the frame on show comes from. A video's picture is a strip
 * of its frames drawn by FFmpeg, which reads every file the editor can; the webview's
 * video element is the fallback where there is none.
 */
export function MediaTile({ media, offline, ...tile }: MediaTileProps) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const url = offline ? "" : convertFileSrc(media.path);
  const strip = useFilmstrip(media, offline);

  const scrub = (event: React.MouseEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    const fraction = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
    // Written straight to the element: this fires on every pointer move, and a render
    // per move to place a one pixel line would be a poor trade.
    event.currentTarget.style.setProperty("--scrub", String(fraction));
    if (strip) {
      const frame = Math.min(strip.frames - 1, Math.floor(fraction * strip.frames));
      event.currentTarget.style.setProperty("--frame", String(frame));
      return;
    }
    const video = videoRef.current;
    if (!video || !Number.isFinite(video.duration)) return;
    video.currentTime = fraction * video.duration;
  };

  const resetScrub = (event: React.MouseEvent<HTMLDivElement>) => {
    event.currentTarget.style.setProperty("--frame", "0");
    if (videoRef.current) videoRef.current.currentTime = POSTER_SECONDS;
  };

  return (
    <BinTile
      {...tile}
      label={media.name}
      title={media.path}
      kind={media.kind}
      detail={formatDuration(media.durationUs)}
      scrub={media.kind === "video" ? { onMouseMove: scrub, onMouseLeave: resetScrub } : undefined}
      picture={
        <>
          {!offline && media.kind === "video" && strip && (
            <img
              className="bin-tile-strip"
              src={strip.url}
              alt=""
              draggable={false}
              style={{ "--frames": strip.frames } as React.CSSProperties}
            />
          )}
          {!offline && media.kind === "video" && strip === null && (
            <video ref={videoRef} src={`${url}#t=${POSTER_SECONDS}`} muted preload="metadata" playsInline />
          )}
          {!offline && media.kind === "image" && <img src={url} alt="" draggable={false} />}
          {(offline || media.kind === "audio") && (
            <span className="bin-tile-glyph" aria-hidden>
              <Icon name={offline ? "warning" : "audio"} />
            </span>
          )}
          {offline && <span className="bin-tile-badge">Offline</span>}
          {!offline && media.kind === "video" && <span className="bin-tile-scrub" aria-hidden />}
        </>
      }
    />
  );
}
