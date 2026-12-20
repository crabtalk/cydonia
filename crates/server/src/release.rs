//! The published cydonia-server binary of this build's version, kept in a
//! cache directory once its sha256 matches the one published beside it.

use crate::{NAME, VERSION};
use anyhow::{Context as _, ensure};
use cupola::client::platform::{Arch, Os, Platform};
use sha2::{Digest as _, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    time::Duration,
};

const RELEASES: &str = "https://github.com/crabtalk/cydonia/releases/download";
/// The most a download may hold.
const LIMIT: u64 = 256 << 20;
const TIMEOUT: Duration = Duration::from_secs(120);
const SUM_SUFFIX: &str = ".sha256";
const EXECUTABLE: u32 = 0o755;
/// The platforms a binary is published for.
const PUBLISHED: [Platform; 3] = [
    Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    },
    Platform {
        os: Os::Linux,
        arch: Arch::Aarch64,
    },
    Platform {
        os: Os::MacOs,
        arch: Arch::Aarch64,
    },
];

/// One platform's binary of [`VERSION`], published as
/// `cydonia-server-<version>-<platform>` with its sha256 as the first word of
/// `<asset>.sha256`.
pub struct Release {
    platform: Platform,
}

impl Release {
    pub fn new(platform: Platform) -> Self {
        Self { platform }
    }

    /// The asset's file name.
    pub fn asset(&self) -> String {
        format!("{NAME}-{VERSION}-{}", self.platform)
    }

    /// The binary in `cache`, downloaded first unless the one there matches
    /// the sha256 kept beside it. Blocks until it is there. Refused for a
    /// platform outside [`PUBLISHED`].
    pub fn fetch(&self, cache: &Path) -> anyhow::Result<PathBuf> {
        ensure!(
            PUBLISHED.contains(&self.platform),
            "Cydonia does not run on {}",
            self.platform
        );
        let name = self.asset();
        let path = cache.join(&name);
        let sums = cache.join(format!("{name}{SUM_SUFFIX}"));
        if let (Ok(bytes), Ok(sum)) = (fs::read(&path), fs::read(&sums))
            && Self::sum(&sum).is_ok_and(|sum| Self::digest(&bytes) == sum)
        {
            fs::set_permissions(&path, fs::Permissions::from_mode(EXECUTABLE))?;
            return Ok(path);
        }
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .build()
            .new_agent();
        let download = |file: &str| -> anyhow::Result<Vec<u8>> {
            let url = format!("{RELEASES}/v{VERSION}/{file}");
            agent
                .get(&url)
                .call()
                .with_context(|| format!("download {url}"))?
                .body_mut()
                .with_config()
                .limit(LIMIT)
                .read_to_vec()
                .with_context(|| format!("download {url}"))
        };
        let expected = Self::sum(&download(&format!("{name}{SUM_SUFFIX}"))?)?;
        let bytes = download(&name)?;
        ensure!(
            !bytes.is_empty() && Self::digest(&bytes) == expected,
            "{name} does not match its published sha256"
        );
        // The binary is written before its sum: a crash between the two leaves
        // a cache miss, never an unchecked binary.
        artifact::fs::save(&path, &bytes)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(EXECUTABLE))?;
        artifact::fs::save(&sums, &expected)?;
        Ok(path)
    }

    fn digest(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    /// The lowercase hex sha256 a sums file starts with.
    fn sum(file: &[u8]) -> anyhow::Result<String> {
        let text = std::str::from_utf8(file)?;
        let sum = text.split_whitespace().next().unwrap_or_default();
        ensure!(
            sum.len() == 64 && sum.bytes().all(|c| c.is_ascii_hexdigit()),
            "not a sha256: {sum:?}"
        );
        Ok(sum.to_ascii_lowercase())
    }
}
