// The same set as `is_hidden` in crates/core/src/text.rs; a test compares them.
const HIDDEN =
  /[\x00-\x08\x0B-\x1F\x7F-\x9F\u00AD\u034F\u061C\u115F\u1160\u17B4\u17B5\u180B-\u180F\u200B-\u200F\u2028-\u202E\u2060-\u206F\u3164\uFE00-\uFE0F\uFEFF\uFFA0\uFFF0-\uFFFB\u{1BCA0}-\u{1BCA3}\u{1D173}-\u{1D17A}\u{E0000}-\u{E0FFF}]/u;

// The variation selector and the joiner are part of the picture only inside a
// whole emoji sequence. Anywhere else they stay visible.
const PICTURE = String.raw`(?=\p{Emoji})\p{Extended_Pictographic}(?:\uFE0F|\p{Emoji_Modifier})?`;
const EMOJI = String.raw`[#*0-9]\uFE0F\u20E3|${PICTURE}(?:\u200D${PICTURE})*`;
const PATTERN = new RegExp(`(${EMOJI})|${HIDDEN.source}`, "gu");

/** Spells out characters that a screen would hide or that reorder the text. */
export function spell(text: string): string {
  return text.replace(
    PATTERN,
    (c, emoji?: string) => emoji ?? `<U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}>`,
  );
}
