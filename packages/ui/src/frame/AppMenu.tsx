import { Menu } from "lucide-react";
import { Button } from "../components/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "../components/dropdown-menu";
import { commands, shortcutFor, type CommandId, type Os } from "../shell";
import { useText } from "../text";

export interface AppMenuProps {
  readonly os: Os;
  readonly run: (id: CommandId) => void;
  readonly available: (id: CommandId) => boolean;
}

export function AppMenu({ os, run, available }: AppMenuProps) {
  const text = useText();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={text.frame.appMenu}
            className="text-foreground/65 hover:bg-foreground/6 hover:text-foreground"
          />
        }
      >
        <Menu />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="min-w-56">
        {commands
          .filter((command) => command.menu !== null)
          .map((command) => {
            const keys = shortcutFor(command.id, os);
            return (
              <DropdownMenuItem
                key={command.id}
                disabled={!available(command.id)}
                onClick={() => {
                  run(command.id);
                }}
              >
                {text.commands[command.id]}
                {keys === null ? null : <DropdownMenuShortcut>{keys}</DropdownMenuShortcut>}
              </DropdownMenuItem>
            );
          })}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
