import type { StyleProps, ThemeStyles } from "../../shell";

function Line({
  color,
  width,
  height = 2,
  opacity = 1,
}: {
  color: string;
  width: string;
  height?: number;
  opacity?: number;
}) {
  return <i className="block rounded-[2px]" style={{ backgroundColor: color, width, height, opacity }} />;
}

function Pane({ props }: { readonly props: StyleProps }) {
  return (
    <span
      className="flex min-w-0 flex-1 overflow-hidden rounded-[3px]"
      style={{ backgroundColor: props.background, boxShadow: `inset 0 0 0 0.5px ${props.border}` }}
    >
      <span className="w-[28%] flex-none" style={{ backgroundColor: props.sidebar }} />
      <span className="flex min-w-0 flex-1 flex-col justify-center gap-[3px] px-1">
        <span className="flex items-center gap-[3px]">
          <i
            className="block size-[7px] flex-none rounded-full"
            style={{
              backgroundColor: props.primary,
              boxShadow: `0 0 0 1px ${props.background}, 0 0 0 1.5px ${props.border}`,
            }}
          />
          <Line color={props.foreground} width="60%" opacity={0.6} />
        </span>
        <Line color={props["muted-foreground"]} width="85%" opacity={0.4} />
        <Line color={props["muted-foreground"]} width="50%" opacity={0.4} />
      </span>
    </span>
  );
}

export function ThemePreview({ styles }: { readonly styles: ThemeStyles }) {
  return (
    <span className="flex size-full gap-0.5">
      <Pane props={styles.light} />
      <Pane props={styles.dark} />
    </span>
  );
}

const swatchKeys = ["primary", "accent", "secondary", "border"] as const;

export function Swatches({ styles }: { readonly styles: ThemeStyles }) {
  return (
    <span className="flex flex-none gap-0.5" aria-hidden>
      {swatchKeys.map((key) => (
        <i
          key={key}
          className="block size-3 rounded-[3px] ring-1 ring-foreground/12"
          style={{ backgroundColor: `light-dark(${styles.light[key]}, ${styles.dark[key]})` }}
        />
      ))}
    </span>
  );
}
