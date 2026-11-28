//! Built-in reference documents, served as MCP resources and, to a client on
//! the skills extension, as skills: each one a skill of one file, its
//! `SKILL.md`.

use crate::proto::Error;
use prompts::resources::Resource;
use serde_json::{Value, json};

pub fn list(params: Option<&Value>, hidden: &[&str]) -> Result<Value, Error> {
    if params
        .and_then(|params| params.get("cursor"))
        .is_some_and(|cursor| !cursor.is_null())
    {
        return Err(Error::invalid_params(
            "unknown resource cursor; omit it to list all resources",
        ));
    }
    Ok(json!({
        "resources": prompts::resources::list().iter().filter(|resource| !hidden.contains(&resource.name)).map(|resource| json!({
            "uri": resource.uri(),
            "name": resource.name,
            "description": resource.description,
            "mimeType": "text/markdown",
            "size": resource.content.len(),
        })).collect::<Vec<_>>()
    }))
}

pub fn read(params: Option<&Value>, hidden: &[&str]) -> Result<Value, Error> {
    let uri = params
        .and_then(|params| params.get("uri"))
        .and_then(Value::as_str)
        .ok_or_else(|| Error::invalid_params("uri is required, as a string"))?;
    let resource = Resource::at(uri)
        .filter(|resource| !hidden.contains(&resource.name))
        .ok_or_else(|| {
            Error::new(
                crate::proto::RESOURCE_NOT_FOUND,
                format!("no resource {uri}"),
            )
        })?;
    Ok(json!({ "contents": [{
        "uri": resource.uri(),
        "mimeType": "text/markdown",
        "text": resource.content,
    }] }))
}

/// `skills/list`: every reference document no switched-off tool set hides.
pub fn skills(hidden: &[&str]) -> Value {
    json!({
        "skills": prompts::resources::list()
            .iter()
            .filter(|resource| !hidden.contains(&resource.name))
            .map(skill)
            .collect::<Vec<_>>()
    })
}

/// `skills/get`: the one `uri` names, which must be its `SKILL.md`.
pub fn skill_at(params: Option<&Value>, hidden: &[&str]) -> Result<Value, Error> {
    let uri = params
        .and_then(|params| params.get("uri"))
        .and_then(Value::as_str)
        .ok_or_else(|| Error::invalid_params("uri is required, as a string"))?;
    let resource = Resource::at(uri)
        .filter(|resource| resource.uri() == uri && !hidden.contains(&resource.name))
        .ok_or_else(|| {
            Error::invalid_params(format!("no skill {uri}")).with(json!({ "uri": uri }))
        })?;
    Ok(json!({ "skill": skill(resource) }))
}

fn skill(resource: &Resource) -> Value {
    let frontmatter: Value =
        serde_json::from_str(resource.frontmatter).expect("frontmatter bundled as JSON");
    json!({
        "uri": resource.uri(),
        "frontmatter": frontmatter,
        "resources": [{
            "uri": resource.uri(),
            "digest": resource.digest,
            "size": resource.content.len(),
        }],
    })
}
