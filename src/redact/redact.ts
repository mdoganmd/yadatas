import type { RefObject } from "react";
import type { DraftOp, DraftView, Fill } from "../api/core";

export type RedactTool = "area" | "text" | "find";

export const FILLS = ["white", "black", "textOnly"] as const satisfies readonly Fill[];

export interface RedactState {
  open: boolean;
  tool: RedactTool;
  fill: Fill;
  findOpen: boolean;
}

export const initialRedactState: RedactState = { open: false, tool: "area", fill: "white", findOpen: false };

export type DraftCancelRef = RefObject<(() => boolean) | null>;

export interface DraftOverlay {
  state: RedactState;
  drafts: DraftView[];
  selected?: DraftView;
  locked: boolean;
  cancelRef: DraftCancelRef;
  onSelect(draft: DraftView): void;
  onOp(op: DraftOp): void;
}
