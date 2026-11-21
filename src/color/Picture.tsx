import { useEffect, useRef } from "react";

/**
 * A small picture the shell has drawn: RGBA bytes as base64, put on a canvas. What a
 * node's picture and a shot's graded thumbnail both are. Empty while there is none,
 * which is the same box without a picture.
 */
export function Picture({
  picture,
  width,
  height,
  className,
}: {
  picture?: string;
  width: number;
  height: number;
  className?: string;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const context = canvas.current?.getContext("2d");
    if (!context) return;
    if (!picture) {
      context.clearRect(0, 0, width, height);
      return;
    }
    const bytes = Uint8ClampedArray.from(atob(picture), (c) => c.charCodeAt(0));
    if (bytes.length === width * height * 4) context.putImageData(new ImageData(bytes, width, height), 0, 0);
  }, [picture, width, height]);
  return <canvas ref={canvas} className={className} width={width} height={height} aria-hidden />;
}
