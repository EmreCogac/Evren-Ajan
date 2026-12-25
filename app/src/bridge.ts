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
