//! The saved hosts, in a TOML file: a `next` id and one `[[host]]` table per
//! host, with its `id`, `name` and `transport`: `"ssh"` with a `destination`
//! and optional `port`, or `"local"`. A table without a `transport` reads as
//! `"ssh"`.

use std::{collections::HashSet, fmt, fs, io, path::PathBuf};

use anyhow::{Context as _, bail};
use serde::{Deserialize, Serialize};

use crate::{
    client::{
        host::HostId,
        ssh::{Endpoint, Host},
    },
    services::fs::Replacement,
};

/// One saved host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    id: HostId,
    #[serde(default)]
    name: String,
    #[serde(flatten)]
    reach: Reach,
}

/// The transport a saved host is reached through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "lowercase", try_from = "Fields")]
pub enum Reach {
    /// Over the system `ssh`.
    Ssh(Host),
    /// The server binary run as a child process on this machine.
    Local,
}

/// A [`Reach`]'s fields as read, before [`Reach::try_from`] checks them.
#[derive(Deserialize)]
struct Fields {
    transport: Option<Kind>,
    destination: Option<String>,
    port: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Ssh,
    Local,
}

/// The saved hosts as last written to their file.
pub(crate) struct Hosts {
    path: PathBuf,
    file: File,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct File {
    /// The id the next added host gets.
    #[serde(default)]
    next: u64,
    #[serde(default, rename = "host")]
    hosts: Vec<Saved>,
}

/// A host's name: trimmed, and not empty.
struct Name(String);

impl Saved {
    pub fn id(&self) -> HostId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn reach(&self) -> &Reach {
        &self.reach
    }
}

impl TryFrom<Fields> for Reach {
    type Error = anyhow::Error;

    fn try_from(fields: Fields) -> anyhow::Result<Self> {
        match fields.transport.unwrap_or(Kind::Ssh) {
            Kind::Ssh => {
                let destination = fields
                    .destination
                    .context("an ssh host needs a destination")?;
                Ok(Self::Ssh(Host::try_from(Endpoint {
                    destination,
                    port: fields.port,
                })?))
            }
            Kind::Local => Ok(Self::Local),
        }
    }
}

impl From<Host> for Reach {
    fn from(host: Host) -> Self {
        Self::Ssh(host)
    }
}

impl fmt::Display for Reach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ssh(host) => host.fmt(f),
            Self::Local => f.write_str("local"),
        }
    }
}

impl Hosts {
    /// Reads the file at `path`; none there reads as no hosts. A host without
    /// a name reads as named by its endpoint, a host whose id came earlier in
    /// the file is skipped, and `next` reads as above every id.
    pub(crate) fn load(path: PathBuf) -> anyhow::Result<Self> {
        let mut file: File = match fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("read {}", path.display()))?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => File::default(),
            Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
        };
        let mut seen = HashSet::new();
        file.hosts.retain(|saved| seen.insert(saved.id));
        for saved in &mut file.hosts {
            match Name::new(&saved.name) {
                Some(name) => saved.name = name.0,
                None => saved.name = saved.reach.to_string(),
            }
            file.next = file.next.max(saved.id.get() + 1);
        }
        Ok(Self { path, file })
    }

    pub(crate) fn list(&self) -> &[Saved] {
        &self.file.hosts
    }

    pub(crate) fn get(&self, id: HostId) -> Option<&Saved> {
        self.file.hosts.iter().find(|saved| saved.id == id)
    }

    pub(crate) fn add(&mut self, name: &str, reach: Reach) -> anyhow::Result<HostId> {
        let name = Name::parse(name)?;
        let mut file = self.file.clone();
        let id = HostId::new(file.next);
        file.next += 1;
        file.hosts.push(Saved {
            id,
            name: name.0,
            reach,
        });
        self.write(file)?;
        Ok(id)
    }

    pub(crate) fn rename(&mut self, id: HostId, name: &str) -> anyhow::Result<()> {
        let name = Name::parse(name)?;
        let mut file = self.file.clone();
        let saved = file
            .hosts
            .iter_mut()
            .find(|saved| saved.id == id)
            .with_context(|| format!("no host {id}"))?;
        saved.name = name.0;
        self.write(file)
    }

    pub(crate) fn remove(&mut self, id: HostId) -> anyhow::Result<()> {
        let mut file = self.file.clone();
        let before = file.hosts.len();
        file.hosts.retain(|saved| saved.id != id);
        if file.hosts.len() == before {
            bail!("no host {id}");
        }
        self.write(file)
    }

    /// Replaces the file with `file` through a temporary file beside it, and
    /// keeps `file` once it is in place.
    fn write(&mut self, file: File) -> anyhow::Result<()> {
        let text = toml::to_string(&file).context("encode the hosts")?;
        let written = (|| {
            if let Some(dir) = self.path.parent() {
                fs::create_dir_all(dir)?;
            }
            Replacement::beside(&self.path, text.as_bytes())?.land(&self.path)
        })();
        written.with_context(|| format!("write {}", self.path.display()))?;
        self.file = file;
        Ok(())
    }
}

impl Name {
    fn new(name: &str) -> Option<Self> {
        let name = name.trim();
        (!name.is_empty()).then(|| Self(name.to_owned()))
    }

    fn parse(name: &str) -> anyhow::Result<Self> {
        Self::new(name).context("a host needs a name")
    }
}
