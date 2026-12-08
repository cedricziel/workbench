//! Built-in factory skills, the `SKILL.md` format, and the digests a skill's
//! manifest carries.

use crate::agents::{Skill, SkillFile, AGENT_TOOLS, PLACEHOLDERS};
use crate::api;
use crate::webhook::sha256_hex;
use include_dir::{include_dir, Dir};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

static EMBEDDED: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/skills");

/// The skill that routes to the others; it lists first and opens the guidance.
const ROUTER: &str = "workbench-factory";

/// The text of one skill file and how to read it.
#[derive(Debug, Clone, Serialize)]
pub struct SkillFileContent {
    pub path: String,
    pub media_type: &'static str,
    pub text: String,
}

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

/// Splits text rendered by [`render_skill_md`] back into name, description,
/// and body.
pub(crate) fn parse_skill_md(text: &str) -> Result<(String, String, String), String> {
    let rest = text
        .strip_prefix("---\nname: ")
        .ok_or("missing `name` frontmatter")?;
    let (name, rest) = rest.split_once('\n').ok_or("truncated frontmatter")?;
    let rest = rest
        .strip_prefix("description: ")
        .ok_or("missing `description` frontmatter")?;
    let (description, rest) = rest.split_once('\n').ok_or("truncated frontmatter")?;
    let description = serde_json::from_str(description)
        .map_err(|err| format!("description is not a double-quoted scalar: {err}"))?;
    let body = rest
        .strip_prefix("---\n\n")
        .ok_or("frontmatter is not closed by a blank line")?;
    Ok((name.to_string(), description, body.to_string()))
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

struct Builtin {
    skill: Skill,
    /// File text by path relative to the skill directory.
    files: BTreeMap<String, String>,
}

/// An embedded skill that cannot be served, named so the defect is findable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("built-in skill `{skill}` is invalid: {reason}")]
pub struct CatalogError {
    pub skill: String,
    pub reason: String,
}

impl CatalogError {
    fn new(skill: &str, reason: impl Into<String>) -> Self {
        Self {
            skill: skill.to_string(),
            reason: reason.into(),
        }
    }
}

static CATALOG: LazyLock<Result<Vec<Builtin>, CatalogError>> =
    LazyLock::new(|| build_catalog(&EMBEDDED));

/// Checks that every embedded skill can be served. Startup calls this and
/// refuses to serve on error, so a broken `SKILL.md` fails the process with a
/// message instead of surfacing later inside a request.
pub fn validate_builtin_catalog() -> Result<(), CatalogError> {
    CATALOG.as_ref().map(|_| ()).map_err(Clone::clone)
}

/// The validated catalog. A catalog that failed validation serves no
/// built-ins; startup has already refused to run in that case.
fn catalog() -> &'static [Builtin] {
    CATALOG.as_deref().unwrap_or_default()
}

fn build_catalog(root: &Dir<'static>) -> Result<Vec<Builtin>, CatalogError> {
    let mut catalog = root
        .dirs()
        .map(build_builtin)
        .collect::<Result<Vec<_>, _>>()?;
    catalog.sort_by(|a, b| {
        (a.skill.name != ROUTER, &a.skill.name).cmp(&(b.skill.name != ROUTER, &b.skill.name))
    });
    Ok(catalog)
}

fn build_builtin(dir: &Dir<'static>) -> Result<Builtin, CatalogError> {
    let name = dir
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            CatalogError::new(
                &dir.path().display().to_string(),
                "the directory name is not UTF-8",
            )
        })?
        .to_string();
    let mut files = BTreeMap::new();
    collect_files(&name, dir, dir, &mut files)?;
    files.extend(generated_files(&name));

    let skill_md = files
        .get(SKILL_FILE)
        .ok_or_else(|| CatalogError::new(&name, format!("{SKILL_FILE} is missing")))?;
    let (declared, description, body) = parse_skill_md(skill_md)
        .map_err(|err| CatalogError::new(&name, format!("{SKILL_FILE} is malformed: {err}")))?;
    if declared != name {
        return Err(CatalogError::new(
            &name,
            format!("{SKILL_FILE} declares the name `{declared}`, which must match the directory"),
        ));
    }

    let manifest = files
        .iter()
        .map(|(path, text)| file_entry(path, text))
        .collect();
    Ok(Builtin {
        skill: Skill {
            name,
            description,
            body,
            builtin: true,
            files: manifest,
            created_at: None,
            updated_at: None,
        },
        files,
    })
}

fn collect_files(
    skill: &str,
    root: &Dir<'static>,
    dir: &Dir<'static>,
    out: &mut BTreeMap<String, String>,
) -> Result<(), CatalogError> {
    for file in dir.files() {
        let path = file
            .path()
            .strip_prefix(root.path())
            .map_err(|_| {
                CatalogError::new(
                    skill,
                    format!("{} is outside the skill directory", file.path().display()),
                )
            })?
            .to_string_lossy()
            .into_owned();
        let text = file.contents_utf8().ok_or_else(|| {
            CatalogError::new(
                skill,
                format!("{} is not valid UTF-8", file.path().display()),
            )
        })?;
        out.insert(path, text.to_string());
    }
    for child in dir.dirs() {
        collect_files(skill, root, child, out)?;
    }
    Ok(())
}

/// Reference files rendered from code so they cannot drift from it.
fn generated_files(skill: &str) -> Vec<(String, String)> {
    match skill {
        ROUTER => vec![("references/tools.md".to_string(), render_tools())],
        "event-agents" => vec![
            (
                "references/agent-tools.md".to_string(),
                render_agent_tools(),
            ),
            (
                "references/placeholders.md".to_string(),
                render_placeholders(),
            ),
        ],
        _ => Vec::new(),
    }
}

struct ToolEntry {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    area: &'static str,
}

/// Areas in the order `tools.md` lists them.
const AREAS: [&str; 6] = [
    "Factory status",
    "Projects and attempts",
    "Board",
    "Code workspaces",
    "Event agents",
    "Skills",
];

fn area(path: &str) -> &'static str {
    if path.starts_with("/api/workspaces") {
        "Code workspaces"
    } else if path.starts_with("/api/skills") {
        "Skills"
    } else if [
        "/api/deliveries",
        "/api/agents",
        "/api/triggers",
        "/api/runs",
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
    {
        "Event agents"
    } else if path.ends_with("/board") || path.contains("/stages") || path.contains("/work-items") {
        "Board"
    } else if path == "/api/health" || path == "/api/overview" {
        "Factory status"
    } else {
        "Projects and attempts"
    }
}

fn render_tools() -> String {
    let entries: Vec<ToolEntry> = api::OPERATIONS
        .iter()
        .filter_map(|operation| {
            let mcp = operation.mcp.as_ref()?;
            Some(ToolEntry {
                name: mcp.name,
                title: mcp.title,
                description: mcp.description,
                area: operation.path.map(area).unwrap_or("Projects and attempts"),
            })
        })
        .collect();

    let mut out = String::from(
        "# Tool reference\n\nGenerated from the factory's operation registry. Every tool \
         below is available over MCP and in the console.\n",
    );
    for heading in AREAS {
        out.push_str(&format!("\n## {heading}\n"));
        for entry in entries.iter().filter(|entry| entry.area == heading) {
            out.push_str(&format!(
                "\n### `{}`\n\n{}. {}\n",
                entry.name, entry.title, entry.description
            ));
        }
    }
    out
}

fn render_agent_tools() -> String {
    let mut out = String::from(
        "# Agent tools\n\nGenerated from the agent tool list. An agent definition lists \
         at least one of these in `tools`.\n\n",
    );
    for tool in AGENT_TOOLS {
        out.push_str(&format!("- `{tool}`\n"));
    }
    out
}

fn render_placeholders() -> String {
    let mut out = String::from(
        "# Prompt placeholders\n\nGenerated from the trigger placeholder list. Write \
         `{{name}}` in a trigger prompt. A name outside this list is rejected, and a \
         placeholder the event does not carry makes the prompt fail to render.\n\n",
    );
    for placeholder in PLACEHOLDERS {
        out.push_str(&format!("- `{{{{{placeholder}}}}}`\n"));
    }
    out
}

/// Built-in skills: the router first, then the rest by name.
pub fn builtin_skills() -> Vec<Skill> {
    catalog()
        .iter()
        .map(|builtin| builtin.skill.clone())
        .collect()
}

/// The advice both surfaces give a model: the router skill, an index of the
/// other built-in skills, and how to load one.
pub fn guidance() -> Result<String, CatalogError> {
    CATALOG.as_ref().map_err(Clone::clone)?;
    let router = find(ROUTER)
        .ok_or_else(|| CatalogError::new(ROUTER, "the router skill is not embedded"))?;
    let mut out = router.skill.body.trim_end().to_string();
    out.push_str("\n\nSkills for specific jobs:\n");
    for builtin in catalog()
        .iter()
        .filter(|builtin| builtin.skill.name != ROUTER)
    {
        out.push_str(&format!(
            "- {}: {}\n",
            builtin.skill.name, builtin.skill.description
        ));
    }
    out.push_str(
        "\nLoad a skill before its job: call `get_skill` with its name, read its reference \
         files with `read_skill_file`, or read `skill://<name>/SKILL.md` where your client \
         supports skill resources, for example `skill://workbench-factory/SKILL.md`.",
    );
    Ok(out)
}

pub fn builtin_skill(name: &str) -> Option<Skill> {
    find(name).map(|builtin| builtin.skill.clone())
}

pub fn is_builtin(name: &str) -> bool {
    find(name).is_some()
}

/// The text of one file of a built-in skill, by normalized relative path.
pub fn builtin_file(name: &str, path: &str) -> Option<String> {
    find(name)?.files.get(path).cloned()
}

fn find(name: &str) -> Option<&'static Builtin> {
    catalog().iter().find(|builtin| builtin.skill.name == name)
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
    fn rendered_skill_md_parses_back() {
        let text = render_skill_md("demo", AWKWARD, "Line one.\n\nLine two.\n");
        let (name, description, body) = parse_skill_md(&text).unwrap();
        assert_eq!(name, "demo");
        assert_eq!(description, AWKWARD);
        assert_eq!(body, "Line one.\n\nLine two.\n");
        assert_eq!(text, render_skill_md(&name, &description, &body));
    }

    #[test]
    fn parsing_rejects_malformed_frontmatter() {
        assert!(parse_skill_md("no frontmatter").is_err());
        assert!(parse_skill_md("---\nname: x\ndescription: plain\n---\n\nbody").is_err());
        assert!(parse_skill_md("---\nname: x\ndescription: \"d\"\n---\nbody").is_err());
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

    #[test]
    fn built_ins_list_the_router_first_then_by_name() {
        let names: Vec<String> = builtin_skills().into_iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "workbench-factory",
                "changing-code",
                "diagnosing-failures",
                "event-agents",
                "shipping-attempts",
                "working-the-board",
            ]
        );
        for skill in builtin_skills() {
            assert!(skill.builtin);
            assert!(skill.created_at.is_none() && skill.updated_at.is_none());
            assert!(is_builtin(&skill.name));
        }
        assert!(!is_builtin("rust"));
        assert!(builtin_skill("missing").is_none());
    }

    #[test]
    fn checked_in_skill_files_match_their_rendered_form() {
        let mut checked = 0;
        for dir in EMBEDDED.dirs() {
            let file = dir
                .get_file(dir.path().join(SKILL_FILE))
                .expect("every skill directory has a SKILL.md");
            let text = file.contents_utf8().expect("SKILL.md is UTF-8");
            let (name, description, body) = parse_skill_md(text).unwrap();
            assert_eq!(render_skill_md(&name, &description, &body), text, "{name}");
            checked += 1;
        }
        assert_eq!(checked, 6);
    }

    #[test]
    fn manifests_match_the_files_they_list() {
        for skill in builtin_skills() {
            assert_eq!(skill.files[0].path, SKILL_FILE, "{}", skill.name);
            for file in &skill.files {
                let text = builtin_file(&skill.name, &file.path).unwrap();
                assert_eq!(file.size, text.len());
                assert_eq!(file.digest, digest(text.as_bytes()));
            }
        }
    }

    #[test]
    fn generated_references_cover_the_code_they_describe() {
        let tools = builtin_file(ROUTER, "references/tools.md").unwrap();
        for operation in api::OPERATIONS {
            let Some(mcp) = operation.mcp.as_ref() else {
                continue;
            };
            assert!(
                tools.contains(&format!("`{}`", mcp.name)),
                "{}",
                operation.id
            );
        }

        let agent_tools = builtin_file("event-agents", "references/agent-tools.md").unwrap();
        for tool in AGENT_TOOLS {
            assert!(agent_tools.contains(&format!("`{tool}`")), "{tool}");
        }
        let placeholders = builtin_file("event-agents", "references/placeholders.md").unwrap();
        for placeholder in PLACEHOLDERS {
            assert!(
                placeholders.contains(&format!("`{{{{{placeholder}}}}}`")),
                "{placeholder}"
            );
        }
    }

    #[test]
    fn every_registry_operation_lands_in_a_listed_area() {
        for operation in api::OPERATIONS {
            if operation.mcp.is_some() {
                assert!(
                    AREAS.contains(&operation.path.map(area).unwrap_or("Projects and attempts")),
                    "{}",
                    operation.id
                );
            }
        }
    }

    #[test]
    fn guidance_is_the_router_body_an_index_and_a_loading_line() {
        let text = guidance().unwrap();
        let router = builtin_skill(ROUTER).unwrap();
        assert!(text.starts_with(router.body.trim_end()));
        for skill in builtin_skills().iter().filter(|skill| skill.name != ROUTER) {
            assert!(
                text.contains(&format!("- {}: {}\n", skill.name, skill.description)),
                "{}",
                skill.name
            );
        }
        assert!(!text.contains(&format!("- {ROUTER}:")));
        for needle in [
            "`get_skill`",
            "`read_skill_file`",
            "skill://<name>/SKILL.md",
            "skill://workbench-factory/SKILL.md",
        ] {
            assert!(text.contains(needle), "{needle}");
        }
    }

    const TOOL_PREFIXES: [&str; 16] = [
        "list_", "get_", "create_", "update_", "delete_", "submit_", "wait_", "move_", "start_",
        "open_", "close_", "read_", "write_", "run_", "publish_", "post_",
    ];

    /// Every `(skill, path, text)` of every built-in file, generated ones included.
    fn all_files() -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for skill in builtin_skills() {
            for file in &skill.files {
                let text = builtin_file(&skill.name, &file.path).unwrap();
                out.push((skill.name.clone(), file.path.clone(), text));
            }
        }
        out
    }

    /// Backticked identifiers that look like a tool name.
    fn tool_mentions(text: &str) -> Vec<&str> {
        text.split('`')
            .skip(1)
            .step_by(2)
            .filter(|span| {
                span.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                    && TOOL_PREFIXES.iter().any(|prefix| span.starts_with(prefix))
            })
            .collect()
    }

    #[test]
    fn tool_mentions_name_real_tools() {
        let mut mentions = 0;
        for (skill, path, text) in all_files() {
            for tool in tool_mentions(&text) {
                let known = api::OPERATIONS
                    .iter()
                    .any(|operation| operation.mcp.as_ref().is_some_and(|mcp| mcp.name == tool))
                    || AGENT_TOOLS.contains(&tool);
                assert!(known, "{skill}/{path} mentions unknown tool `{tool}`");
                mentions += 1;
            }
        }
        assert!(mentions > 0);
    }

    #[test]
    fn relative_links_resolve_to_files_of_the_same_skill() {
        for (skill, path, text) in all_files().iter().filter(|(_, path, _)| path == SKILL_FILE) {
            let mut rest = text.as_str();
            while let Some((_, after)) = rest.split_once("](") {
                let (target, tail) = after.split_once(')').expect("link is closed");
                rest = tail;
                if target.contains("://") || target.starts_with('#') {
                    continue;
                }
                assert!(
                    builtin_file(skill, target).is_some(),
                    "{skill}/{path} links to missing `{target}`"
                );
            }
        }
    }

    #[test]
    fn guidance_fits_the_instruction_budget() {
        let size = guidance().unwrap().len();
        assert!(size <= 8 * 1024, "guidance is {size} bytes");
    }

    #[test]
    fn the_router_ships_its_skill_file_and_concepts() {
        let skill = builtin_skill(ROUTER).unwrap();
        let paths: Vec<&str> = skill.files.iter().map(|file| file.path.as_str()).collect();
        for path in [SKILL_FILE, "references/concepts.md", "references/tools.md"] {
            assert!(paths.contains(&path), "{path}");
        }
    }

    use include_dir::{DirEntry, File};

    fn skill_dir(path: &'static str, files: &'static [DirEntry<'static>]) -> Dir<'static> {
        Dir::new(path, files)
    }

    fn rejected(root: &Dir<'static>) -> CatalogError {
        match build_catalog(root) {
            Ok(_) => panic!("the malformed catalog was accepted"),
            Err(err) => err,
        }
    }

    #[test]
    fn a_malformed_embedded_skill_is_an_error_naming_the_skill() {
        static BAD: [DirEntry<'static>; 1] = [DirEntry::File(File::new(
            "broken/SKILL.md",
            b"no frontmatter here",
        ))];
        static DIRS: [DirEntry<'static>; 1] = [DirEntry::Dir(Dir::new("broken", &BAD))];
        let err = rejected(&skill_dir("", &DIRS));
        assert_eq!(err.skill, "broken");
        assert!(err.to_string().contains("`broken`"), "{err}");
        assert!(err.reason.contains("malformed"), "{err}");
    }

    #[test]
    fn an_embedded_skill_without_skill_md_is_an_error() {
        static FILES: [DirEntry<'static>; 1] = [DirEntry::File(File::new("empty/notes.md", b"x"))];
        static DIRS: [DirEntry<'static>; 1] = [DirEntry::Dir(Dir::new("empty", &FILES))];
        let err = rejected(&skill_dir("", &DIRS));
        assert_eq!(err.skill, "empty");
        assert!(err.reason.contains("SKILL.md is missing"), "{err}");
    }

    #[test]
    fn an_embedded_skill_that_misnames_itself_is_an_error() {
        static FILES: [DirEntry<'static>; 1] = [DirEntry::File(File::new(
            "alpha/SKILL.md",
            b"---\nname: beta\ndescription: \"d\"\n---\n\nbody",
        ))];
        static DIRS: [DirEntry<'static>; 1] = [DirEntry::Dir(Dir::new("alpha", &FILES))];
        let err = rejected(&skill_dir("", &DIRS));
        assert_eq!(err.skill, "alpha");
        assert!(err.reason.contains("`beta`"), "{err}");
    }

    #[test]
    fn a_non_utf8_embedded_file_is_an_error_naming_the_file() {
        static FILES: [DirEntry<'static>; 1] = [DirEntry::File(File::new(
            "bin/references/blob.md",
            &[0xff, 0xfe],
        ))];
        static REFS: [DirEntry<'static>; 1] = [DirEntry::Dir(Dir::new("bin/references", &FILES))];
        static DIRS: [DirEntry<'static>; 1] = [DirEntry::Dir(Dir::new("bin", &REFS))];
        let err = rejected(&skill_dir("", &DIRS));
        assert_eq!(err.skill, "bin");
        assert!(err.reason.contains("blob.md"), "{err}");
        assert!(err.reason.contains("UTF-8"), "{err}");
    }

    #[test]
    fn the_shipped_catalog_validates_and_guidance_is_available() {
        validate_builtin_catalog().unwrap();
        assert!(guidance().is_ok());
    }
}
