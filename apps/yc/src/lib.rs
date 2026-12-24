//! The Y Combinator directory: companies from yc-oss, founders from each
//! company's page on www.ycombinator.com, kept in the service's own tables. A
//! batch is refreshed in steps, `refresh` and then `read_pages` a few companies
//! at a time, each a call short enough for its limits.

pub mod scrape;
pub mod store;

use berm_lang::{
    Error, Result, Schema,
    http::{self, Request, Response},
    tool,
};
use scrape::{Batch, Company, Founder, YC_OSS};

/// The most company pages one call reads.
const PAGES: usize = 8;

/// The batches, newest first.
#[derive(Schema)]
pub struct Batches {
    pub batches: Vec<Batch>,
}

#[derive(Schema)]
pub struct Companies {
    pub companies: Vec<Company>,
}

#[derive(Schema)]
pub struct Founders {
    pub founders: Vec<Founder>,
}

#[derive(Schema)]
pub struct Read {
    /// Each page that could not be read, as the company's name and why.
    pub failed: Vec<String>,
}

/// Show the Y Combinator directory
///
/// The batches kept, newest first, on a page to browse them. Empty until
/// `update_batches` is called.
#[tool(
    access = "public",
    query,
    ui = "directory",
    prompt = "show the Y Combinator directory"
)]
pub fn directory() -> Result<Batches> {
    Ok(Batches {
        batches: store::batches()?,
    })
}

/// Fetch the list of batches
///
/// Reads yc-oss and keeps the batches it lists in place of those kept before.
#[tool(access = "public", prompt = "update the list of YC batches")]
pub fn update_batches() -> Result<Batches> {
    let batches = Batch::list(&get(&format!("{YC_OSS}/meta.json"))?)?;
    store::keep_batches(&batches)?;
    Ok(Batches { batches })
}

/// List a batch's companies
///
/// The companies kept for it, by name. Empty for a batch never refreshed.
#[tool(
    access = "public",
    query,
    prompt = "which companies are in YC winter 2025"
)]
pub fn companies(
    /// The batch's slug, such as `winter-2025`.
    batch: String,
) -> Result<Companies> {
    Ok(Companies {
        companies: store::companies(&batch)?,
    })
}

/// List a company's founders
///
/// The founders its page named when it was last read.
#[tool(access = "public", query, prompt = "who founded this YC company")]
pub fn founders(
    /// The company's slug.
    company: String,
) -> Result<Founders> {
    Ok(Founders {
        founders: store::founders(&company)?,
    })
}

/// Fetch a batch's companies
///
/// Reads yc-oss and keeps the companies it lists for the batch, in place of
/// those kept before. What their own pages say, the founders among it, is kept
/// until `read_pages` reads each again.
#[tool(access = "public", prompt = "refresh the companies of YC winter 2025")]
pub fn refresh(
    /// The batch's slug, such as `winter-2025`.
    batch: String,
) -> Result<Companies> {
    let known = store::batches()?
        .into_iter()
        .find(|held| held.slug == batch);
    let known = known.ok_or("no such batch: `update_batches` fetches the list")?;
    let listed = Company::list(&known.slug, &get(&known.url())?)?;
    store::keep_companies(&known.slug, &listed)?;
    Ok(Companies {
        companies: store::companies(&known.slug)?,
    })
}

/// Read companies' pages on ycombinator.com
///
/// Keeps each one's founders, place, year and partner. Takes up to 8 companies,
/// and only ones `refresh` has fetched.
#[tool(access = "public", prompt = "read the founders of these YC companies")]
pub fn read_pages(
    /// The companies' slugs.
    companies: Vec<String>,
) -> Result<Read> {
    if companies.len() > PAGES {
        return Err(format!("{PAGES} companies at most").into());
    }
    let mut held = Vec::new();
    for slug in &companies {
        held.extend(store::company(slug)?);
    }
    let requests: Vec<_> = held
        .iter()
        .map(|company| Request::new("GET", &company.url, &[], b""))
        .collect();
    let answers = http::fetch_all(&requests)?;
    drop(requests);
    let mut failed = Vec::new();
    for (mut company, answer) in held.into_iter().zip(answers) {
        let read = answer
            .map_err(Error::from)
            .and_then(|page| ok(&page))
            .and_then(|page| Ok(company.read_page(&page)?));
        match read {
            Ok(founders) => store::keep_page(&company, &founders)?,
            Err(why) => failed.push(format!("{} ({why})", company.name)),
        }
    }
    Ok(Read { failed })
}

fn get(url: &str) -> Result<String> {
    ok(&http::fetch("GET", url, &[], b"")?)
}

/// A response's body as text, when it is a 2xx.
fn ok(response: &Response) -> Result<String> {
    match response.is_success() {
        true => Ok(String::from_utf8_lossy(&response.body).into_owned()),
        false => Err(format!("HTTP {}", response.status).into()),
    }
}
