/** Every call into the core goes through this module. The shapes follow `app/src-tauri`. */
import { Channel, invoke } from "@tauri-apps/api/core";

export type Switch = {
  enabled: boolean;
  locked: boolean;
  explanation: string;
  /** The change waits for the next conversation. */
  nextChat?: boolean;
};
export type Status = {
  signedIn: boolean;
  mode: "secure" | "open";
  masking: Switch;
  memory: Switch;
  history: Switch;
  policyProblem: string | null;
  openMode: OpenModeStatus;
};
export type OpenModeStatus = {
  /** `false` in a public build: there is nothing to switch. */
  available: boolean;
  /** The administrator does not permit it. */
  locked: boolean;
  /** Another provider is set up; until then everything goes to EVREN. */
  provider: boolean;
};
export type ProviderKind = "openai" | "anthropic";
/** What the core tells of the saved provider; never its key. */
export type ProviderInfo = {
  kind: ProviderKind;
  address: string;
  host: string;
  lookalike: boolean;
  model: string;
  hasKey: boolean;
};
/** What the user typed. An empty key means the one saved for this address. */
export type ProviderForm = {
  kind: ProviderKind;
  address: string;
  key: string;
  /** The server name the user confirmed. */
  host: string;
};
export type Terms = { accepted: boolean; version: number; text: string | null };
export type Quota = { remainingTokens: number | null };
export type AppInfo = { version: string };

// Settings screen and wizard (T3.20). `modified` is whatever `Date` can read.
export type MemoryRecord = {
  id: string;
  section: string;
  sectionTitle: string;
  text: string;
  modified: number | string;
};
export type Skill = { name: string; description: string; source: "builtIn" | "user"; ignoredFields: string[] };
export type SkillList = { skills: Skill[]; problems: string[] };
export type SkillPreview = {
  name: string;
  description: string;
  body: string;
  ignoredFields: string[];
  exists: boolean;
};
export type HideList = { entries: string[]; active: boolean };
export type ProxyStatus = { needed: boolean; saved: boolean };

// The screen helper (T7.6). `id` is a handle the core gave; the page never names a path.
export type ScreenProgram = { id: number; name: string; path: string };
export type ScreenStatus = {
  /** Windows can be read on this system. */
  available: boolean;
  enabled: boolean;
  locked: boolean;
  explanation: string;
  programs: ScreenProgram[];
  /** The open conversation gets the screen tools only when a new one starts. */
  nextChat: boolean;
};
export type ScreenWindow = { id: number; program: string; title: string; refusal: string | null; added: boolean };
/** A step of a screen tool; `program` is `null` while the open windows are listed. */
export type ScreenUse = { kind: "read" | "act"; program: string | null };

/** The same domain as the API. Shown to the user; `portal_open` has its own copy. */
export const PORTAL_URL = "https://evren.ssyz.org.tr";

/** A rejected command carries `{ code, message }`, see `components/connection-error.ts`. */
export type Bridge = {
  appInfo(): Promise<AppInfo>;
  status(): Promise<Status>;
  keySave(key: string): Promise<void>;
  termsGet(): Promise<Terms>;
  termsAccept(version: number): Promise<void>;
  models(): Promise<{ id: string }[]>;
  quota(): Promise<Quota>;
  /** The portal's address, shown as text to copy. `null` if it is not known. */
  portalAddress: string | null;

  keyDelete(): Promise<void>;
  settingsSet(changes: { masking?: boolean; memory?: boolean; history?: boolean }): Promise<Status>;
  /** `version` is that of the warning the user has just agreed to. */
  openModeOn(version: number): Promise<void>;
  /** Resolves with something the user still has to be told, if anything. */
  openModeOff(): Promise<string | null>;
  /** `null` while no provider is saved. */
  providerGet(): Promise<ProviderInfo | null>;
  providerPreview(address: string): Promise<{ host: string; lookalike: boolean }>;
  /** Resolves with the provider's model names. Sends nothing the user wrote. */
  providerTest(form: ProviderForm): Promise<string[]>;
  providerSave(form: ProviderForm, model: string): Promise<void>;
  providerDelete(): Promise<void>;
  portalOpen(): Promise<void>;
  /** Both read the clipboard inside the core; the key never comes to the page. */
  clipboardKeyFind(): Promise<{ found: boolean }>;
  clipboardKeySave(): Promise<void>;
  memoryList(): Promise<MemoryRecord[]>;
  memoryReplace(id: string, text: string): Promise<void>;
  memoryDelete(id: string): Promise<void>;
  memoryClear(): Promise<void>;
  skills(): Promise<SkillList>;
  skillPick(): Promise<SkillPreview | null>;
  skillAdd(name: string): Promise<void>;
  skillRemove(name: string): Promise<void>;
  hideList(): Promise<HideList>;
  hideAdd(entry: string): Promise<{ notHiddenAlone: string[] }>;
  hideRemove(entry: string): Promise<void>;
  proxyStatus(): Promise<ProxyStatus>;
  /** The values only go to the core; nothing gives them back. */
  proxySave(username: string, password: string): Promise<void>;
  proxyDelete(): Promise<void>;
  screenStatus(): Promise<ScreenStatus>;
  screenSet(on: boolean): Promise<ScreenStatus>;
  screenWindowList(): Promise<ScreenWindow[]>;
  screenAdd(id: number): Promise<ScreenStatus>;
  /** Opens the file dialog; `null` when it was closed. */
  screenPick(): Promise<ScreenStatus | null>;
  screenRemove(id: number): Promise<ScreenStatus>;
};

export const tauriBridge: Bridge = {
  appInfo: () => invoke("app_info"),
  status: () => invoke("status"),
  keySave: (key) => invoke("key_save", { key }),
  termsGet: () => invoke("terms"),
  termsAccept: (version) => invoke("terms_accept", { version }),
  models: () => invoke("models"),
  quota: () => invoke("quota"),
  portalAddress: PORTAL_URL,

  keyDelete: () => invoke("key_delete"),
  settingsSet: (changes) => invoke("settings_set", changes),
  openModeOn: (version) => invoke("open_mode_on", { version }),
  openModeOff: () => invoke("open_mode_off"),
  providerGet: () => invoke("provider_get"),
  providerPreview: (address) => invoke("provider_preview", { address }),
  providerTest: (form) => invoke("provider_test", { ...form }),
  providerSave: (form, model) => invoke("provider_save", { ...form, model }),
  providerDelete: () => invoke("provider_delete"),
  portalOpen: () => invoke("portal_open"),
  clipboardKeyFind: () => invoke("clipboard_key_find"),
  clipboardKeySave: () => invoke("clipboard_key_save"),
  memoryList: () => invoke("memory_list"),
  memoryReplace: (id, text) => invoke("memory_replace", { id, text }),
  memoryDelete: (id) => invoke("memory_delete", { id }),
  memoryClear: () => invoke("memory_clear"),
  skills: () => invoke("skills"),
  skillPick: () => invoke("skill_pick"),
  skillAdd: (name) => invoke("skill_add", { name }),
  skillRemove: (name) => invoke("skill_remove", { name }),
  hideList: () => invoke("hide_list"),
  hideAdd: (entry) => invoke("hide_add", { entry }),
  hideRemove: (entry) => invoke("hide_remove", { entry }),
  proxyStatus: () => invoke("proxy_status"),
  proxySave: (username, password) => invoke("proxy_save", { username, password }),
  proxyDelete: () => invoke("proxy_delete"),
  screenStatus: () => invoke("screen_status"),
  screenSet: (on) => invoke("screen_set", { on }),
  screenWindowList: () => invoke("screen_windows"),
  screenAdd: (id) => invoke("screen_add", { id }),
  screenPick: () => invoke("screen_pick"),
  screenRemove: (id) => invoke("screen_remove", { id }),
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
  | { type: "tool"; id: Id; title: string; target: string; state: ToolState; screen?: ScreenUse }
  | ({ type: "approval" } & ApprovalRequest)
  | { type: "quota"; remainingTokens: number | null }
  | { type: "notice"; text: string }
  /** The saved model cannot be used; the choice is automatic again. */
  | { type: "modelReset"; text: string };
export type SavedTurn = { role: "user" | "assistant"; text: string };
/** `updated` is in milliseconds. `folder` is where the conversation was made. */
export type ChatSummary = { id: string; title: string; folder: string | null; updated: number };
/** Newest first. `current` is the open one, if it is saved. */
export type ChatList = { chats: ChatSummary[]; current: string | null; unreadable: number };
export type OpenedChat = {
  turns: SavedTurn[];
  /** Set when the conversation was made in another folder; the folder stays as it is. */
  otherFolder: string | null;
  /** Saved without the names of the hide list. */
  oldFormat: boolean;
};

/** `models` is empty when EVREN's list could not be read. */
export type ModelChoice = { chosen: string | null; automatic: string | null; models: { id: string }[] };

export type ChatBridge = {
  modelChoice(): Promise<ModelChoice>;
  /** `null` is automatic. */
  modelSet(id: string | null): Promise<void>;
  folder(): Promise<Folder | null>;
  folderPick(): Promise<Folder | null>;
  drops(listener: (drop: Drop) => void): Promise<void>;
  dropAccept(): Promise<Folder>;
  chatSend(text: string, listener: (message: ChatMessage) => void): Promise<{ ended: "done" | "stopped" }>;
  /** Resolves with something the user still has to be told, if anything. */
  chatStop(): Promise<string | null>;
  chatNew(): Promise<void>;
  approvalAnswer(id: Id, allow: boolean): Promise<void>;
  undoPeek(): Promise<{ target: string } | null>;
  undo(): Promise<{ target: string }>;
  chatList(): Promise<ChatList>;
  chatOpen(id: string): Promise<OpenedChat>;
  chatDelete(id: string): Promise<{ wasCurrent: boolean }>;
  /** Deletes every saved conversation. */
  chatForget(): Promise<void>;
  linkOpen(url: string): Promise<void>;
};

function channel<T>(listener: (message: T) => void): Channel<T> {
  const made = new Channel<T>();
  made.onmessage = listener;
  return made;
}

export const tauriChatBridge: ChatBridge = {
  modelChoice: () => invoke("model_choice"),
  modelSet: (id) => invoke("model_set", { id }),
  folder: () => invoke("folder"),
  folderPick: () => invoke("folder_pick"),
  drops: (listener) => invoke("drops", { channel: channel(listener) }),
  dropAccept: () => invoke("drop_accept"),
  chatSend: (text, listener) => invoke("chat_send", { text, channel: channel(listener) }),
  chatStop: () => invoke("chat_stop"),
  chatNew: () => invoke("chat_new"),
  approvalAnswer: (id, allow) => invoke("approval_answer", { id, allow }),
  undoPeek: () => invoke("undo_peek"),
  undo: () => invoke("undo"),
  chatList: () => invoke("chat_list"),
  chatOpen: (id) => invoke("chat_open", { id }),
  chatDelete: (id) => invoke("chat_delete", { id }),
  chatForget: () => invoke("chat_forget"),
  linkOpen: (url) => invoke("link_open", { url }),
};
