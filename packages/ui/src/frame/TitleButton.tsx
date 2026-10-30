import type { ReactNode } from "react";
import { Button } from "../components/button";
import { Kbd } from "../components/kbd";
import { Tooltip, TooltipContent, TooltipTrigger } from "../components/tooltip";

export interface TitleButtonProps {
  readonly label: string;
  readonly shortcut: string | null;
  readonly disabled?: boolean;
  readonly onClick?: () => void;
  readonly children: ReactNode;
}

export function TitleButton({ label, shortcut, disabled, onClick, children }: TitleButtonProps) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={label}
            disabled={disabled}
            onClick={onClick}
            className="text-foreground/65 hover:bg-foreground/6 hover:text-foreground dark:hover:bg-foreground/8"
          />
        }
      >
        {children}
      </TooltipTrigger>
      <TooltipContent side="bottom">
        {label}
        {shortcut === null ? null : <Kbd>{shortcut}</Kbd>}
      </TooltipContent>
    </Tooltip>
  );
}
