/** Every call into the core goes through this module. The shapes follow `app/src-tauri`. */
import { invoke } from "@tauri-apps/api/core";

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
  settingsSet(changes: { masking?: boolean; memory?: boolean }): Promise<Status>;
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
};
