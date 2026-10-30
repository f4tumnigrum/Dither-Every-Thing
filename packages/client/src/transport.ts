export const MAX_MESSAGE_BYTES = 8 * 1024 * 1024;

export interface Transport {
  send(text: string): void;
  onMessage(handler: (text: string) => void): () => void;
  onClose(handler: () => void): () => void;
  close(): void;
}

export class MessageTooLarge extends Error {
  readonly bytes: number;

  constructor(bytes: number) {
    super(`message of ${String(bytes)} bytes exceeds ${String(MAX_MESSAGE_BYTES)}`);
    this.name = "MessageTooLarge";
    this.bytes = bytes;
  }
}

export function utf8Length(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    if (unit < 0x80) {
      bytes += 1;
    } else if (unit < 0x800) {
      bytes += 2;
    } else if (unit >= 0xd800 && unit < 0xdc00 && isLowSurrogate(text.charCodeAt(i + 1))) {
      bytes += 4;
      i++;
    } else {
      bytes += 3;
    }
  }
  return bytes;
}

function isLowSurrogate(unit: number): boolean {
  return unit >= 0xdc00 && unit < 0xe000;
}
