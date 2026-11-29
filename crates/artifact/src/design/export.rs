//! A design written out: as static site files — each artboard's directory as
//! it is, and for a whole design an `index.html` at the root that lays the
//! artboards out in their rows and columns — or as one standalone page.

use crate::{
    design::{Cell, Design, INDEX, inline},
    fs,
};
use std::{
    collections::HashSet,
    io::Write as _,
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// What an export is written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    /// A directory at the path, made there.
    Folder,
    /// One `.zip` file at the path, holding what the folder would.
    Zip,
    /// One `.html` file at the path that opens with nothing beside it: an
    /// artboard with everything it loads written in, or for a whole design
    /// the root page with each artboard so written into its frame.
    Html,
}

/// How the root page frames an artboard: by the path of its page, or the
/// page itself.
enum Frame {
    Src(String),
    Doc(String),
}

/// One file of an export: where it goes inside it, and its bytes.
struct File {
    at: PathBuf,
    bytes: Vec<u8>,
}

impl Design {
    /// Write this design, whose files are under `dir`, to `to` as `package`.
    /// With `artboard`, that artboard alone, its `index.html` at the root;
    /// without, every artboard in a directory of its own named after its
    /// title, and an `index.html` at the root showing them all.
    ///
    /// Answers the references a [`Package::Html`] left as they were: files
    /// not in the artboard's directory.
    pub fn export(
        &self,
        dir: &Path,
        artboard: Option<&str>,
        to: &Path,
        package: Package,
    ) -> anyhow::Result<Vec<String>> {
        // A folder is never written into; a file is replaced.
        anyhow::ensure!(
            package != Package::Folder || !to.exists(),
            "{} is already there",
            to.display()
        );
        if let Some(id) = artboard {
            anyhow::ensure!(
                self.artboards.iter().any(|artboard| artboard.id == id),
                "no artboard {id} in this design"
            );
        }
        if package == Package::Html {
            let mut left = Vec::new();
            let page = match artboard {
                Some(id) => inline::page(&dir.join(id), &mut left)?,
                None => {
                    let mut boards = Vec::new();
                    for (artboard, cell) in self.artboards.iter().zip(self.cells()) {
                        let page = inline::page(&dir.join(&artboard.id), &mut left)?;
                        boards.push((Frame::Doc(page), artboard.title.as_str(), cell));
                    }
                    self.gallery(&boards)
                }
            };
            left.sort();
            left.dedup();
            fs::save(to, page.as_bytes())?;
            return Ok(left);
        }
        let files = match artboard {
            Some(id) => collect(&dir.join(id), Path::new(""))?,
            None => self.site(dir)?,
        };
        match package {
            Package::Folder | Package::Html => {
                for file in files {
                    fs::save(&to.join(&file.at), &file.bytes)?;
                }
            }
            Package::Zip => {
                let mut zip = ZipWriter::new(std::fs::File::create(to)?);
                let options =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                for file in files {
                    let name = file
                        .at
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/");
                    zip.start_file(name, options)?;
                    zip.write_all(&file.bytes)?;
                }
                zip.finish()?;
            }
        }
        Ok(Vec::new())
    }

    /// Every artboard's files under a directory named after its title, and
    /// the root `index.html` over them.
    fn site(&self, dir: &Path) -> anyhow::Result<Vec<File>> {
        let mut taken = HashSet::from([INDEX.to_owned()]);
        let mut files = Vec::new();
        let mut boards = Vec::new();
        for (artboard, cell) in self.artboards.iter().zip(self.cells()) {
            let name = unique(slug(&artboard.title), &mut taken);
            files.extend(collect(&dir.join(&artboard.id), Path::new(&name))?);
            boards.push((
                Frame::Src(format!("{name}/{INDEX}")),
                artboard.title.as_str(),
                cell,
            ));
        }
        files.push(File {
            at: PathBuf::from(INDEX),
            bytes: self.gallery(&boards).into_bytes(),
        });
        Ok(files)
    }

    /// The root page: each artboard live in a frame at the design's viewport,
    /// in its row and column, under its title.
    fn gallery(&self, boards: &[(Frame, &str, Cell)]) -> String {
        let (width, height) = (self.viewport.width, self.viewport.height);
        let cells: String = boards
            .iter()
            .map(|(frame, title, cell)| {
                let (caption, source) = match frame {
                    Frame::Src(path) => (
                        format!("<a href=\"{path}\">{}</a>", escape(title)),
                        format!("src=\"{path}\""),
                    ),
                    Frame::Doc(page) => (escape(title), format!("srcdoc=\"{}\"", escape(page))),
                };
                format!(
                    "<figure style=\"grid-row:{};grid-column:{}\"><figcaption>{caption}</figcaption><iframe {source} width=\"{width}\" height=\"{height}\" loading=\"lazy\" title=\"{}\"></iframe></figure>",
                    cell.row + 1,
                    cell.column + 1,
                    escape(title),
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "<!doctype html>\n<html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title>\n<style>body{{margin:0;padding:32px;background:#f4f4f5;font:14px/1.4 -apple-system,BlinkMacSystemFont,system-ui,sans-serif;color:#18181b}}h1{{margin:0 0 24px;font-size:20px;font-weight:600}}main{{display:grid;grid-auto-columns:{width}px;gap:40px;align-items:start}}figure{{margin:0}}figcaption{{margin:0 0 8px}}figcaption a{{color:inherit;text-decoration:none}}iframe{{display:block;border:1px solid #d4d4d8;border-radius:6px;background:#fff}}</style></head>\n<body><h1>{}</h1>\n<main>\n{cells}\n</main></body></html>\n",
            escape(self.label()),
            escape(self.label()),
        )
    }
}

/// Every file under `from`, placed under `under`. Files a save is still
/// writing are left out.
fn collect(from: &Path, under: &Path) -> anyhow::Result<Vec<File>> {
    anyhow::ensure!(
        from.join(INDEX).is_file(),
        "{} has no {INDEX}",
        from.display()
    );
    let mut files = Vec::new();
    let mut pending = vec![from.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else if !fs::is_temporary(&path) {
                let at = under.join(path.strip_prefix(from)?);
                files.push(File {
                    at,
                    bytes: std::fs::read(&path)?,
                });
            }
        }
    }
    Ok(files)
}

/// `title` as a directory name: lowercase letters, digits and single hyphens.
fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.trim().chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-').to_owned();
    match slug.is_empty() {
        true => "artboard".to_owned(),
        false => slug,
    }
}

/// `name`, or `name-2`, `name-3`… where it is already taken.
fn unique(name: String, taken: &mut HashSet<String>) -> String {
    let mut candidate = name.clone();
    let mut n = 2;
    while !taken.insert(candidate.clone()) {
        candidate = format!("{name}-{n}");
        n += 1;
    }
    candidate
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
