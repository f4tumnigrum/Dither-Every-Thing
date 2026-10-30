import { Pause, Play } from "lucide-react";
import { Button } from "../../components/button";
import { Slider } from "../../components/slider";
import { useReadable } from "../../hooks/use-readable";
import { Segmented } from "../../settings/controls";
import { useStudio } from "../context";
import { seconds } from "../motion/time";
import { defaultLoop } from "../recipe";
import type { OpenWork } from "../studio";
import { useStudioText } from "../text";

const loops = ["2", "4", "6", "8"] as const;

/** `time` in seconds as `0:00.0`. */
function clockText(time: number): string {
  const minutes = Math.floor(time / 60);
  const rest = time - minutes * 60;
  return `${String(minutes)}:${rest.toFixed(1).padStart(4, "0")}`;
}

/**
 * The work's time, under the stage, for as long as it moves: play and pause, the frame shown, and
 * how long the loop is when nothing in the work sets its length.
 */
export function Transport({ open }: { readonly open: OpenWork }) {
  const studio = useStudio();
  const t = useStudioText().transport;
  const clock = useReadable(studio.clock);
  const playhead = useReadable(studio.playhead);
  const playing = useReadable(studio.playing);
  if (clock.frames <= 1) {
    return null;
  }
  const rate = seconds(clock.fps);
  const loop = open.recipe.loop ?? defaultLoop;
  return (
    <div
      role="group"
      aria-label={t.label}
      className="glass absolute bottom-3 left-1/2 flex w-[min(36rem,calc(100%-1.5rem))] -translate-x-1/2 items-center gap-2.5 rounded-full py-1 pr-3 pl-1"
    >
      <Button
        variant="ghost"
        size="icon-sm"
        className="rounded-full"
        aria-label={playing ? t.pause : t.play}
        title={`${playing ? t.pause : t.play} (Space)`}
        onClick={() => {
          studio.toggle();
        }}
      >
        {playing ? <Pause /> : <Play />}
      </Button>
      <Slider
        className="min-w-0 flex-1"
        value={[playhead]}
        min={0}
        max={clock.frames - 1}
        step={1}
        label={t.position}
        onValueChange={(next) => {
          studio.pause();
          studio.seek(typeof next === "number" ? next : (next[0] ?? 0));
        }}
      />
      <output className="flex-none font-mono text-ui-micro text-muted-foreground tabular-nums">
        {clockText(playhead / rate)} / {clockText(clock.frames / rate)}
      </output>
      {open.recipe.source.motion === undefined ? (
        <Segmented
          label={t.loop}
          value={loops.find((value) => Number(value) === loop) ?? "4"}
          options={loops.map((value) => ({ value, label: t.seconds(Number(value)) }))}
          onValueChange={(value) => {
            studio.commit({ ...open.recipe, loop: Number(value) });
          }}
        />
      ) : null}
    </div>
  );
}
