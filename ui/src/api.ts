import { Channel, invoke } from "@tauri-apps/api/core";

export interface EditorState {
  status: string;
  wordCount: string;
  canCorrect: boolean;
  canUndo: boolean;
  canCopy: boolean;
  copySucceeded: boolean;
  correcting: boolean;
}

export interface ModelState {
  status: string;
  progress: number | null;
  error: boolean;
}

export interface CorrectionSegment {
  before: string;
  after: string;
}

export interface Update {
  editor: EditorState;
  model: ModelState | null;
  activation: number;
  revision: number;
  text: string | null;
  correctionDiff: CorrectionSegment[] | null;
  focus: boolean;
  animations: boolean;
}

export interface Shortcuts {
  correct: string;
  copyAll: string;
  close: string;
}

interface Bootstrap {
  language: string;
  theme: "graphite" | "light" | "system";
  labels: Record<string, string>;
  shortcuts: Shortcuts;
  initial: Update;
}

export type Action =
  | { type: "edit"; text: string }
  | { type: "revertCorrectionSegment"; expectedText: string; text: string }
  | { type: "correct" | "copy" | "undo" | "retry" };

export function connect(onUpdate: (update: Update) => void): Promise<Bootstrap> {
  return invoke("connect", { updates: new Channel(onUpdate) });
}

export function frontendReady(): Promise<void> {
  return invoke("frontend_ready");
}

export function editorAction(activation: number, revision: number, action: Action): Promise<void> {
  return invoke("editor_action", { activation, revision, action });
}

export function readClipboard(): Promise<string | null> {
  return invoke("read_clipboard");
}

export function writeClipboard(text: string): Promise<void> {
  return invoke("write_clipboard", { text });
}

export function closeEditor(): Promise<void> {
  return invoke("close_editor");
}
