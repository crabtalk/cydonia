//! Built-in resources, embedded at build time and shared by agent transports.
//!
//! Add `resources/<name>.md` with YAML `name` and `description` fields.
//! Rebuilding validates and bundles it automatically. Resource Markdown is embedded.

/// Every resource is a skill: `skill://<name>/SKILL.md`, its one file.
pub const SCHEME: &str = "skill://";
const FILE: &str = "/SKILL.md";

/// What a resource's URI was before it was a skill's. Still read.
pub const LEGACY_PREFIX: &str = "cydonia://resources/";

pub struct Resource {
    pub name: &'static str,
    pub description: &'static str,
    /// The whole `SKILL.md`, frontmatter and all.
    pub content: &'static str,
    /// The frontmatter as a JSON object, every field as written.
    pub frontmatter: &'static str,
    /// `sha256:` and the hex digest of [`Self::content`]'s bytes.
    pub digest: &'static str,
}

impl Resource {
    pub fn uri(&self) -> String {
        format!("{SCHEME}{}{FILE}", self.name)
    }

    /// The resource `uri` names, in its skill form or its legacy one.
    pub fn at(uri: &str) -> Option<&'static Self> {
        let name = uri
            .strip_prefix(SCHEME)
            .and_then(|rest| rest.strip_suffix(FILE))
            .or_else(|| uri.strip_prefix(LEGACY_PREFIX))?;
        read(name)
    }
}

include!(concat!(env!("OUT_DIR"), "/resources.rs"));

pub fn list() -> &'static [Resource] {
    BUILTINS
}

pub fn read(name: &str) -> Option<&'static Resource> {
    BUILTINS.iter().find(|resource| resource.name == name)
}

/// Names and descriptions only; full instructions are loaded on demand.
/// Resources named in `hidden` are left out.
pub fn catalog(hidden: &[&str]) -> String {
    BUILTINS
        .iter()
        .filter(|resource| !hidden.contains(&resource.name))
        .map(|resource| {
            format!(
                "- {} ({}): {}",
                resource.name,
                resource.uri(),
                resource.description
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
