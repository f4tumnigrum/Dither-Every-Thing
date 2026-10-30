export interface RenderKey {
  readonly itemId: string;
  readonly version: number;
}

export interface RenderRequest {
  readonly id: number;
  readonly key: RenderKey;
  readonly text: string;
}

export interface TextBlock {
  readonly kind: "text";
  readonly text: string;
}

export type Block = TextBlock;

export interface RenderResponse {
  readonly id: number;
  readonly blocks: readonly Block[];
}
