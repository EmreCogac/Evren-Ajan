import type { Skill, SkillList, SkillPreview } from "../bridge.ts";
import { spell } from "../chat/hidden.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { actions, alert, confirm, heading, live, load, problem, type Section } from "./shared.ts";

const ignored = (doc: Document, fields: string[]) =>
  fields.length
    ? [el(doc, "p", { class: "hint" }, tr.settings.skills.ignored(fields.map(spell).join(", ")))]
    : [];

/** Skill text is written by someone else, so it is only ever shown as text. */
export function skillsSection({ doc, bridge }: Section): [string, Node[]] {
  const text = tr.settings.skills;
  const body = el(doc, "div");
  const preview = el(doc, "div");
  const progress = live(doc);
  const error = alert(doc);
  const title = heading(doc, "h2", text.listTitle);

  const say = (message: string) => {
    error.textContent = "";
    progress.textContent = message;
  };
  const fail = (failure: unknown) => {
    progress.textContent = "";
    error.textContent = problem(failure);
  };

  const item = (skill: Skill) => {
    const builtIn = skill.source === "builtIn";
    const row = el(
      doc,
      "li",
      { class: "record" },
      el(doc, "h3", {}, spell(skill.name)),
      el(doc, "p", {}, spell(skill.description)),
      el(doc, "p", { class: "hint" }, builtIn ? text.builtIn : text.user),
      ...ignored(doc, skill.ignoredFields),
    );
    // Only what the user added can be removed.
    if (skill.source === "user") {
      const remove = button(doc, text.remove, async () => {
        if (!(await confirm(doc, text.removeTitle(spell(skill.name)), [text.removeBody], text.removeConfirm))) return;
        try {
          await bridge.skillRemove(skill.name);
          await refresh();
          say(text.removed);
          title.focus();
        } catch (failure) {
          fail(failure);
        }
      });
      remove.setAttribute("aria-label", text.removeNamed(spell(skill.name)));
      row.appendChild(actions(doc, remove));
    }
    return row;
  };

  const render = ({ skills, problems }: SkillList) =>
    body.replaceChildren(
      ...(problems.length
        ? [
            el(doc, "h2", {}, text.problems),
            el(doc, "ul", {}, ...problems.map((line) => el(doc, "li", {}, spell(line)))),
          ]
        : []),
      title,
      skills.length ? el(doc, "ul", { class: "records" }, ...skills.map(item)) : el(doc, "p", {}, text.empty),
    );
  const refresh = () => load(doc, body, () => bridge.skills(), render);

  const close = () => {
    preview.replaceChildren();
    pick.focus();
  };

  const showPreview = (skill: SkillPreview) => {
    const top = heading(doc, "h2", text.preview);
    let adding = false;
    const add = button(
      doc,
      text.add,
      async () => {
        if (adding) return;
        adding = true;
        try {
          await bridge.skillAdd(skill.name);
          preview.replaceChildren();
          await refresh();
          say(text.added);
          title.focus();
        } catch (failure) {
          fail(failure);
        }
        adding = false;
      },
      "primary",
    );
    preview.replaceChildren(
      el(
        doc,
        "section",
        { class: "preview" },
        top,
        notice(doc, text.trust, "warning"),
        el(doc, "p", {}, text.name(spell(skill.name))),
        el(doc, "p", {}, text.description(spell(skill.description))),
        ...ignored(doc, skill.ignoredFields),
        ...(skill.exists ? [notice(doc, text.exists, "warning")] : []),
        el(doc, "h3", {}, text.body),
        el(
          doc,
          "div",
          { class: "terms", role: "region", "aria-label": text.body, tabindex: "0" },
          spell(skill.body.replace(/\r\n?/g, "\n")),
        ),
        actions(doc, button(doc, tr.cancel, close), add),
      ),
    );
    top.focus();
  };

  let picking = false;
  const pick: HTMLButtonElement = button(doc, text.pick, async () => {
    // A second press must not open a second file dialog.
    if (picking) return;
    picking = true;
    preview.replaceChildren();
    say(text.picking);
    try {
      const found = await bridge.skillPick();
      say("");
      if (found) showPreview(found);
    } catch (failure) {
      fail(failure);
    }
    picking = false;
  });
  void refresh();

  return [
    tr.settings.sections.skills[0],
    [el(doc, "p", {}, text.intro), actions(doc, pick), progress, error, preview, body],
  ];
}
