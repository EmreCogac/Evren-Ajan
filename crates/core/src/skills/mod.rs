//! Skills: `SKILL.md` files holding instructions the model may load on demand.
//!
//! A skill is text for the model and nothing else. No part of it grants a
//! tool, an approval, network access or a mode, and nothing in a skill folder
//! is ever run. Only `name`, `description` and the body are used; every other
//! front matter field is reported as ignored.

mod parse;

pub use parse::{
    MAX_DESCRIPTION_CHARS, MAX_NAME_CHARS, MAX_SKILL_BYTES, Skill, SkillError, parse_skill,
    validate_skill_name,
};
