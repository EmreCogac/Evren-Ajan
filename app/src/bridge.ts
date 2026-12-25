/** Every call into the core goes through this module. The shapes follow `app/src-tauri`. */
import { Channel, invoke } from "@tauri-apps/api/core";

export type Switch = { enabled: boolean; locked: boolean; explanation: string };
export type Status = {
  signedIn: boolean;
  mode: "secure";
  masking: Switch;
  memory: Switch;
  policyProblem: string | null;
};
export type Terms = { accepted: boolean; version: number; text: string | null };
export type Quota = { remainingTokens: number | null };
export type AppInfo = { version: string };

/** A rejected command carries `{ code, message }`, see `components/connection-error.ts`. */
export type Bridge = {
  appInfo(): Promise<AppInfo>;
  status(): Promise<Status>;
  keySave(key: string): Promise<void>;
  termsGet(): Promise<Terms>;
  termsAccept(version: number): Promise<void>;
  models(): Promise<{ id: string }[]>;
  quota(): Promise<Quota>;
  /** The portal's address, shown as text to copy. `null` until it is known for sure. */
  portalAddress: string | null;
  /** The core has no command for this yet. Without it the memory step offers no choice. */
  setMemory?: (enabled: boolean) => Promise<void>;
};

export const tauriBridge: Bridge = {
  appInfo: () => invoke("app_info"),
  status: () => invoke("status"),
  keySave: (key) => invoke("key_save", { key }),
  termsGet: () => invoke("terms"),
  termsAccept: (version) => invoke("terms_accept", { version }),
  models: () => invoke("models"),
  quota: () => invoke("quota"),
  portalAddress: null,
};

/* Chat, folder, approval, undo and saved conversations (contract part 2). */

export type Folder = { name: string; display: string };
export type Drop = { kind: "folder" | "file"; name: string; inside: boolean };
export type Id = string | number;
export type ToolState = "started" | "done" | "failed" | "denied";
export type ApprovalRequest = {
  id: Id;
  title: string;
  target: string;
  level: "write" | "delete" | "command";
  details: string | null;
};
export type ChatMessage =
  | { type: "reasoning" | "text"; text: string }
  | { type: "tool"; id: Id; title: string; target: string; state: ToolState }
  | ({ type: "approval" } & ApprovalRequest)
  | { type: "quota"; remainingTokens: number | null };
export type SavedTurn = { role: "user" | "assistant"; text: string };

export type ChatBridge = {
  folder(): Promise<Folder | null>;
  folderPick(): Promise<Folder | null>;
  drops(listener: (drop: Drop) => void): Promise<void>;
  dropAccept(): Promise<Folder>;
  chatSend(text: string, listener: (message: ChatMessage) => void): Promise<{ ended: "done" | "stopped" }>;
  chatStop(): Promise<void>;
  approvalAnswer(id: Id, allow: boolean): Promise<void>;
  undoPeek(): Promise<{ target: string } | null>;
  undo(): Promise<{ target: string }>;
  chatKeep(): Promise<void>;
  chatContinue(): Promise<SavedTurn[]>;
  chatForget(): Promise<void>;
  linkOpen(url: string): Promise<void>;
};

function channel<T>(listener: (message: T) => void): Channel<T> {
  const made = new Channel<T>();
  made.onmessage = listener;
  return made;
}

export const tauriChatBridge: ChatBridge = {
  folder: () => invoke("folder"),
  folderPick: () => invoke("folder_pick"),
  drops: (listener) => invoke("drops", { channel: channel(listener) }),
  dropAccept: () => invoke("drop_accept"),
  chatSend: (text, listener) => invoke("chat_send", { text, channel: channel(listener) }),
  chatStop: () => invoke("chat_stop"),
  approvalAnswer: (id, allow) => invoke("approval_answer", { id, allow }),
  undoPeek: () => invoke("undo_peek"),
  undo: () => invoke("undo"),
  chatKeep: () => invoke("chat_keep"),
  chatContinue: () => invoke("chat_continue"),
  chatForget: () => invoke("chat_forget"),
  linkOpen: (url) => invoke("link_open", { url }),
};
