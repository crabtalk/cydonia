//! The `batches`, `companies` and `founders` tables of `migrations/service`.
//! A row crosses to SQL as the JSON object its type is.

use crate::scrape::{Batch, Company, Founder};
use berm_lang::{Error, Result, sql};
use serde::{Serialize, de::DeserializeOwned};

const COMPANY: [&str; 16] = [
    "slug",
    "name",
    "batch",
    "batch_name",
    "one_liner",
    "website",
    "url",
    "logo",
    "status",
    "team_size",
    "industry",
    "tags",
    "city",
    "country",
    "year_founded",
    "partner",
];
/// The columns of a company its own page says.
const PAGE: [&str; 4] = ["city", "country", "year_founded", "partner"];
/// No parameters: a unit would be written as `null`.
const NONE: [(); 0] = [];
const FOUNDER: [&str; 7] = ["company", "name", "title", "bio", "linkedin", "x", "avatar"];

/// The rows of `from`, each an object of its `columns`.
fn read<T: DeserializeOwned>(
    columns: &[&str],
    from: &str,
    params: &impl Serialize,
) -> Result<Vec<T>> {
    let fields: Vec<_> = columns
        .iter()
        .map(|name| format!("'{name}', {name}"))
        .collect();
    let statement = format!("SELECT json_object({}) FROM {from}", fields.join(", "));
    berm_lang::rows::<(String,)>(&statement, params)?
        .into_iter()
        .map(|(row,)| serde_json::from_str(&row).map_err(Error::from))
        .collect()
}

fn run(statement: &str, params: &impl Serialize) -> Result<()> {
    sql(statement, &serde_json::to_string(params)?)?;
    Ok(())
}

/// Insert `rows` into `table`, `then` following the values.
fn write<T: Serialize>(table: &str, columns: &[&str], rows: &[T], then: &str) -> Result<()> {
    let values: Vec<_> = columns
        .iter()
        .map(|name| format!("value ->> '{name}'"))
        .collect();
    run(
        &format!(
            "INSERT INTO {table} ({}) SELECT {} FROM json_each(?) WHERE true {then}",
            columns.join(", "),
            values.join(", ")
        ),
        &(serde_json::to_string(rows)?,),
    )
}

pub fn batches() -> Result<Vec<Batch>> {
    read(&["slug", "name", "count"], "batches ORDER BY rowid", &NONE)
}

/// Keep `batches`, in their order, in place of those kept.
pub fn keep_batches(batches: &[Batch]) -> Result<()> {
    run("DELETE FROM batches", &NONE)?;
    write("batches", &["slug", "name", "count"], batches, "")
}

pub fn company(slug: &str) -> Result<Option<Company>> {
    Ok(read(&COMPANY, "companies WHERE slug = ?", &(slug,))?.pop())
}

/// The companies of a batch, by name.
pub fn companies(batch: &str) -> Result<Vec<Company>> {
    read(
        &COMPANY,
        "companies WHERE batch = ? ORDER BY name COLLATE NOCASE",
        &(batch,),
    )
}

/// Keep `companies` as all of `batch`'s, what each one's page said staying.
pub fn keep_companies(batch: &str, companies: &[Company]) -> Result<()> {
    let listed: Vec<_> = companies.iter().map(|company| &company.slug).collect();
    let gone = "SELECT slug FROM companies WHERE batch = ? \
                AND slug NOT IN (SELECT value FROM json_each(?))";
    let params = (batch, serde_json::to_string(&listed)?);
    run(
        &format!("DELETE FROM founders WHERE company IN ({gone})"),
        &params,
    )?;
    run(
        &format!("DELETE FROM companies WHERE slug IN ({gone})"),
        &params,
    )?;
    let listing: Vec<_> = COMPANY
        .iter()
        .filter(|name| !PAGE.contains(name))
        .map(|name| format!("{name} = excluded.{name}"))
        .collect();
    write(
        "companies",
        &COMPANY,
        companies,
        &format!("ON CONFLICT (slug) DO UPDATE SET {}", listing.join(", ")),
    )
}

/// The founders of a company, as its page orders them.
pub fn founders(company: &str) -> Result<Vec<Founder>> {
    read(
        &FOUNDER,
        "founders WHERE company = ? ORDER BY rowid",
        &(company,),
    )
}

/// Keep what `company`'s page said of it, and `founders` as all of its own.
pub fn keep_page(company: &Company, founders: &[Founder]) -> Result<()> {
    run(
        "UPDATE companies SET city = ?, country = ?, year_founded = ?, partner = ? WHERE slug = ?",
        &(
            &company.city,
            &company.country,
            company.year_founded,
            &company.partner,
            &company.slug,
        ),
    )?;
    run("DELETE FROM founders WHERE company = ?", &(&company.slug,))?;
    write("founders", &FOUNDER, founders, "")
}
