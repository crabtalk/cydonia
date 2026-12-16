//! Local references use `[project]#target`. Hosted references use
//! `user/project/target`, where `user` is an account handle or id.
//!
//! | Written          | Names                                        |
//! | ---------------- | -------------------------------------------- |
//! | `#43`            | entry 43                                     |
//! | `#43:5-7`        | turns 5 to 7 of session #43                  |
//! | `#12:5-7`        | lines 5 to 7 of article #12                  |
//! | `#12#setup`      | the section under article #12's `setup`      |
//! | `#9/2`           | sheet 2 of table #9                          |
//! | `#9!B2:D10`      | cells B2 to D10 of table #9's first sheet    |
//! | `#9/2!C:C`       | column C of table #9's sheet 2               |
//! | `DEV-12`         | card DEV-12                                  |
//! | `foo#43:5`       | turn 5 of session #43 in project `foo`       |
//! | `foo#DEV-12`     | card DEV-12 in project `foo`                 |
//! | `@claude`        | the agent whose handle is `claude`           |
//! | `foo@claude`     | that agent, in project `foo`                 |
//! | `@claude#3`      | that agent's session 3                       |
//! | `@claude#3:5-7`  | turns 5 to 7 of it                           |
//! | `alice/foo/12#setup` | heading in a project on an account      |
//!
//! Each form may be written as a link behind a `cydonia://` scheme:
//! `cydonia://foo#43:5-7`.
//!
//! Parsing only. Which directory `foo` is, what kind of entry `#43` is, and
//! whether a span or an anchor fits that kind, are the caller's to settle.

/// The scheme an entry link is written behind.
pub const SCHEME: &str = "cydonia://";

/// A parsed reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference<'a> {
    /// A local project name or the `user/project` scope of a hosted
    /// reference. Nothing means the project this was written in.
    pub project: Option<&'a str>,
    pub target: Target<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target<'a> {
    /// An entry by its number, and the part of it named after the number.
    Entry {
        number: u64,
        within: Option<Within<'a>>,
    },
    /// A card by its board's key and its number on that board. The key is as
    /// written; keys match case-insensitively.
    Card { key: &'a str, handle: u64 },
    /// An agent by its handle, or one of its sessions by its number among the
    /// agent's, with a run of its turns.
    Agent {
        handle: &'a str,
        session: Option<(u64, Option<Span>)>,
    },
}

/// The part of an entry a reference names after its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Within<'a> {
    /// `:5-7` — a session's turns, an article's lines.
    Span(Span),
    /// `#setup` — an article's heading, by its anchor (see
    /// [`crate::article::anchor`]), and the section under it.
    Heading(&'a str),
    /// `/2` — a table's sheet, by its id, or the first where `id` is
    /// `None`; `!B2:D10` — a range of its cells.
    Sheet {
        id: Option<u64>,
        range: Option<crate::table::Range>,
    },
}

/// A run counted from 1, both ends included. `from <= to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: u64,
    pub to: u64,
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.from == self.to {
            true => write!(f, "{}", self.from),
            false => write!(f, "{}-{}", self.from, self.to),
        }
    }
}

impl<'a> Reference<'a> {
    /// Entry `number` of `project`, or of the project it is written in.
    pub fn entry(project: Option<&'a str>, number: u64, within: Option<Within<'a>>) -> Self {
        Self {
            project,
            target: Target::Entry { number, within },
        }
    }

    /// The account handle or id and project name of a hosted reference.
    pub fn hosted(&self) -> Option<(&'a str, &'a str)> {
        self.project?.split_once('/')
    }

    /// Omit a local project name when `home`. Hosted references keep
    /// their account and project.
    pub fn relative(mut self, home: bool) -> Self {
        if home && self.hosted().is_none() {
            self.project = None;
        }
        self
    }

    /// The reference behind [`SCHEME`]: `cydonia://foo#43`.
    pub fn link(&self) -> String {
        format!("{SCHEME}{self}")
    }
}

/// Written the way [`parse`] reads it.
impl std::fmt::Display for Reference<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.project {
            Some(scope) if self.hosted().is_some() => write!(f, "{scope}/")?,
            Some(project) if matches!(self.target, Target::Agent { .. }) => f.write_str(project)?,
            Some(project) => write!(f, "{project}#")?,
            None if matches!(self.target, Target::Entry { .. }) => f.write_str("#")?,
            None => {}
        }
        self.target.fmt(f)
    }
}

impl std::fmt::Display for Target<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Entry { number, within } => {
                write!(f, "{number}")?;
                match within {
                    Some(Within::Span(span)) => write!(f, ":{span}"),
                    Some(Within::Heading(anchor)) => write!(f, "#{anchor}"),
                    Some(Within::Sheet { id, range }) => {
                        if let Some(id) = id {
                            write!(f, "/{id}")?;
                        }
                        match range {
                            Some(range) => write!(f, "!{range}"),
                            None => Ok(()),
                        }
                    }
                    None => Ok(()),
                }
            }
            Target::Card { key, handle } => write!(f, "{key}-{handle}"),
            Target::Agent { handle, session } => {
                write!(f, "@{handle}")?;
                match session {
                    Some((number, Some(turns))) => write!(f, "#{number}:{turns}"),
                    Some((number, None)) => write!(f, "#{number}"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// Refuses a part `kind` does not have: turns are a session's, lines and
/// headings an article's, sheets a table's. `named` is the reference as
/// written.
pub fn fits(
    named: &str,
    kind: crate::kind::Kind,
    within: Option<Within<'_>>,
) -> Result<(), crate::error::Error> {
    use crate::{error::Error, kind::Kind};
    match (within, kind) {
        (None, _)
        | (Some(Within::Span(_)), Kind::Session | Kind::Article)
        | (Some(Within::Heading(_)), Kind::Article)
        | (Some(Within::Sheet { .. }), Kind::Table) => Ok(()),
        (Some(Within::Heading(_)), Kind::Session) => Err(Error::HeadingNotHeld {
            named: named.to_owned(),
        }),
        (Some(_), kind) => Err(Error::PartNotHeld {
            named: named.to_owned(),
            kind,
        }),
    }
}

/// The name a project goes by in a reference: its directory's.
pub fn project_name(path: &std::path::Path) -> Option<std::borrow::Cow<'_, str>> {
    path.file_name().map(|name| name.to_string_lossy())
}

/// Whether `name`, as written before a `#`, names the project at `path`.
/// Compared exactly.
pub fn names(path: &std::path::Path, name: &str) -> bool {
    path.file_name().is_some_and(|last| last == name)
}

/// Read one reference, or nothing for text that is not one. Surrounding
/// whitespace is not trimmed.
pub fn parse(text: &str) -> Option<Reference<'_>> {
    let text = text.strip_prefix(SCHEME).unwrap_or(text);
    if let Some(at) = text.find('@')
        && !text[..at].contains(['#', '/'])
    {
        let project = &text[..at];
        if !project.is_empty() && !segment(project) {
            return None;
        }
        return Some(Reference {
            project: (!project.is_empty()).then_some(project),
            target: Target::parse(&text[at..])?,
        });
    }
    if let Some((scope, rest)) = text.rsplit_once('/')
        && !scope.contains('#')
    {
        let (account, project) = scope.split_once('/')?;
        if !segment(account) || !segment(project) {
            return None;
        }
        return Some(Reference {
            project: Some(scope),
            target: Target::parse(rest)?,
        });
    }
    let (project, rest) = match text.split_once('#') {
        Some(("", rest)) => (None, rest),
        Some((name, _)) if name.chars().any(|c| c.is_whitespace() || c == ':') => return None,
        Some((name, rest)) => (Some(name), rest),
        None => {
            let (key, handle) = card(text)?;
            return Some(Reference {
                project: None,
                target: Target::Card { key, handle },
            });
        }
    };
    Some(Reference {
        project,
        target: Target::parse(rest)?,
    })
}

/// Whether a project name or account can occupy a reference segment.
pub fn segment(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && !text
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | ':' | '#'))
}

impl<'a> Target<'a> {
    /// An entry segment: a positive number with an optional part, a card
    /// handle, or `@` and an agent's handle.
    pub fn parse(text: &'a str) -> Option<Self> {
        if let Some(agent) = text.strip_prefix('@') {
            let (handle, session) = match agent.split_once('#') {
                Some((handle, session)) => {
                    let (number, turns) = match session.split_once(':') {
                        Some((number, turns)) => (number, Some(range(turns)?)),
                        None => (session, None),
                    };
                    (handle, Some((positive(number)?, turns)))
                }
                None => (agent, None),
            };
            Some(Self::Agent {
                handle: self::agent(handle)?,
                session,
            })
        } else if let Some((number, anchor)) = text.split_once('#') {
            Some(Self::Entry {
                number: positive(number)?,
                within: Some(Within::Heading(heading(anchor)?)),
            })
        } else if let Some((sheet, range)) = text.split_once('!') {
            let (number, id) = match sheet.split_once('/') {
                Some((number, id)) => (number, Some(positive(id)?)),
                None => (sheet, None),
            };
            Some(Self::Entry {
                number: positive(number)?,
                within: Some(Within::Sheet {
                    id,
                    range: Some(range.parse().ok()?),
                }),
            })
        } else if let Some((number, sheet)) = text.split_once('/') {
            Some(Self::Entry {
                number: positive(number)?,
                within: Some(Within::Sheet {
                    id: Some(positive(sheet)?),
                    range: None,
                }),
            })
        } else if let Some((number, span)) = text.split_once(':') {
            Some(Self::Entry {
                number: positive(number)?,
                within: Some(Within::Span(range(span)?)),
            })
        } else if let Some(number) = positive(text) {
            Some(Self::Entry {
                number,
                within: None,
            })
        } else {
            let (key, handle) = card(text)?;
            Some(Self::Card { key, handle })
        }
    }
}

/// A reference still being typed: the project as far as it is written, and
/// the start of what comes after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partial<'a> {
    /// Before a `#`. Nothing means no `#` has been typed, or it opens the text.
    pub project: Option<&'a str>,
    pub target: Prefix<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prefix<'a> {
    /// The leading digits of an entry's number, empty right after a `#`.
    Number(&'a str),
    /// The leading letters and digits of a board's key, before any `-`.
    Key(&'a str),
    /// A board's whole key and the leading digits of a card's number on it,
    /// empty right after the `-`. The key is as written.
    Card { key: &'a str, handle: &'a str },
}

/// Read the start of a reference: `#`, `#4`, `foo#`, `foo#4`, `4`, `DE`,
/// `DEV-`, `DEV-1`. Nothing for text no reference starts with. A bare key or
/// card prefix carries no project; a bare number is an entry's.
pub fn partial(text: &str) -> Option<Partial<'_>> {
    let text = text.strip_prefix(SCHEME).unwrap_or(text);
    let (project, rest) = match text.split_once('#') {
        Some(("", rest)) => (None, rest),
        Some((name, _)) if name.chars().any(|c| c.is_whitespace() || c == ':') => return None,
        Some((name, rest)) => (Some(name), rest),
        None => (None, text),
    };
    let target = if rest.bytes().all(|b| b.is_ascii_digit()) {
        Prefix::Number(rest)
    } else if rest.chars().all(|c| c.is_ascii_alphanumeric()) {
        Prefix::Key(rest)
    } else if let Some((key, handle)) = rest.rsplit_once('-')
        && !key.is_empty()
        && key.chars().all(|c| c.is_ascii_alphanumeric())
        && handle.bytes().all(|b| b.is_ascii_digit())
    {
        Prefix::Card { key, handle }
    } else {
        return None;
    };
    Some(Partial { project, target })
}

/// `KEY-N`, split at the last `-`: a key may end in a digit.
fn card(text: &str) -> Option<(&str, u64)> {
    let (key, handle) = text.rsplit_once('-')?;
    let keyed = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric());
    keyed.then_some(())?;
    Some((key, positive(handle)?))
}

/// An agent's handle: lowercase letters, digits and `-`.
fn agent(text: &str) -> Option<&str> {
    let handle = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    handle.then_some(text)
}

/// An anchor as [`crate::article::anchor`] writes one: letters, digits, `-`
/// and `_`.
fn heading(text: &str) -> Option<&str> {
    let anchored = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_');
    anchored.then_some(text)
}

/// `5` or `5-7`.
fn range(text: &str) -> Option<Span> {
    let (from, to) = match text.split_once('-') {
        Some((from, to)) => (positive(from)?, positive(to)?),
        None => {
            let one = positive(text)?;
            (one, one)
        }
    };
    (from <= to).then_some(Span { from, to })
}

/// Digits only — no sign, no spaces — and above zero.
fn positive(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|n| *n > 0)
}
