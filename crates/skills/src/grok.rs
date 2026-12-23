use std::{
    fs,
    path::{Path, PathBuf},
};
use toml_edit::{Array, DocumentMut, Item, Table, Value, value};

/// `disabled` under `[skills]` in Grok's `config.toml`: the names of the
/// skills switched off, wherever each is. Grok reads the key in no project's
/// file. A file that cannot be read or parsed is never written.
pub(crate) struct Config {
    path: PathBuf,
    doc: Result<DocumentMut, String>,
}

impl Config {
    pub(crate) fn load(home: &Path) -> Self {
        let path = home.join("config.toml");
        let doc = match fs::read_to_string(&path) {
            Ok(text) => text.parse().map_err(|err| format!("{err}")),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(DocumentMut::new()),
            Err(err) => Err(err.to_string()),
        };
        Self { path, doc }
    }

    pub(crate) fn off(&self, name: &str) -> bool {
        self.doc
            .as_ref()
            .ok()
            .and_then(|doc| doc.get("skills")?.get("disabled")?.as_array())
            .is_some_and(|names| names.iter().any(|listed| listed.as_str() == Some(name)))
    }

    pub(crate) fn set(&mut self, name: &str, on: bool) -> anyhow::Result<()> {
        let path = self.path.display().to_string();
        let doc = match &mut self.doc {
            Ok(doc) => doc,
            Err(err) => anyhow::bail!("{path} cannot be read: {err}"),
        };
        let skills = doc
            .entry("skills")
            .or_insert_with(|| Item::Table(Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| anyhow::anyhow!("skills in {path} is not a table"))?;
        let disabled = skills
            .entry("disabled")
            .or_insert_with(|| value(Array::new()))
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("skills.disabled in {path} is not an array"))?;
        disabled.retain(|listed: &Value| listed.as_str() != Some(name));
        if !on {
            disabled.push(name);
        }
        if disabled.is_empty() {
            skills.remove("disabled");
        }
        if skills.is_empty() {
            doc.remove("skills");
        }
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&self.path, doc.to_string())?;
        Ok(())
    }
}
