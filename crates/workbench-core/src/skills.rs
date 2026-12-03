//! The skill file format and the digests a skill's manifest carries.

use crate::agents::SkillFile;
use crate::webhook::sha256_hex;

/// The entry file every skill has.
pub const SKILL_FILE: &str = "SKILL.md";

/// Renders the one `SKILL.md` form for stored and built-in skills. The
/// description is a JSON string, which is also a valid YAML double-quoted
/// scalar, so `:`, quotes, and newlines survive a round trip.
pub fn render_skill_md(name: &str, description: &str, body: &str) -> String {
    let description =
        serde_json::to_string(description).expect("a string always serializes to JSON");
    format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}")
}

/// `sha256:` followed by 64 lowercase hex digits.
pub fn digest(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256_hex(bytes))
}

pub(crate) fn file_entry(path: &str, text: &str) -> SkillFile {
    SkillFile {
        path: path.to_string(),
        size: text.len(),
        digest: digest(text.as_bytes()),
    }
}

/// `.md` files are Markdown; every other skill file is plain text.
pub fn media_type(path: &str) -> &'static str {
    if path.ends_with(".md") {
        "text/markdown"
    } else {
        "text/plain"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWKWARD: &str = "Use: when \"quoted\"\nand multiline\t\\ done";

    #[test]
    fn rendering_escapes_the_description_as_a_double_quoted_scalar() {
        assert_eq!(
            render_skill_md("demo", AWKWARD, "Body.\n"),
            "---\nname: demo\ndescription: \"Use: when \\\"quoted\\\"\\nand multiline\\t\\\\ done\"\n---\n\nBody.\n"
        );
    }

    #[test]
    fn digests_are_prefixed_lowercase_hex() {
        assert_eq!(
            digest(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn media_types_follow_the_extension() {
        assert_eq!(media_type("SKILL.md"), "text/markdown");
        assert_eq!(media_type("references/tools.md"), "text/markdown");
        assert_eq!(media_type("scripts/run.sh"), "text/plain");
    }
}
