//! A design as one PDF: each artboard's page, rendered on its own, joined in
//! order into one document.

use lopdf::{Document, Object, ObjectId};
use std::collections::BTreeMap;

/// The PDFs in `pages` as one document, their pages in the order given.
/// One PDF is answered as it is.
pub fn join(pages: Vec<Vec<u8>>) -> anyhow::Result<Vec<u8>> {
    if pages.len() == 1 {
        return Ok(pages.into_iter().next().unwrap_or_default());
    }
    anyhow::ensure!(!pages.is_empty(), "there is no page to write");
    let mut joined = Document::with_version("1.7");
    let mut next = 1;
    let mut kids: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut objects: BTreeMap<ObjectId, Object> = BTreeMap::new();
    for bytes in pages {
        let mut document = Document::load_mem(&bytes)?;
        document.renumber_objects_with(next);
        next = document.max_id + 1;
        for (_, id) in document.get_pages() {
            kids.insert(id, document.get_object(id)?.to_owned());
        }
        objects.extend(document.objects);
    }

    let mut catalog: Option<(ObjectId, Object)> = None;
    let mut tree: Option<(ObjectId, Object)> = None;
    for (id, object) in objects {
        match object.type_name().unwrap_or(b"") {
            b"Catalog" => {
                catalog.get_or_insert((id, object));
            }
            b"Pages" => {
                tree.get_or_insert((id, object));
            }
            b"Page" | b"Outlines" | b"Outline" => {}
            _ => {
                joined.objects.insert(id, object);
            }
        }
    }
    let (tree_id, tree) = tree.ok_or_else(|| anyhow::anyhow!("a page has no page tree"))?;
    let (catalog_id, catalog) = catalog.ok_or_else(|| anyhow::anyhow!("a page has no catalog"))?;

    for (id, page) in &kids {
        let mut page = page.as_dict()?.clone();
        page.set("Parent", tree_id);
        joined.objects.insert(*id, Object::Dictionary(page));
    }
    let mut tree = tree.as_dict()?.clone();
    tree.set("Count", kids.len() as u32);
    tree.set(
        "Kids",
        kids.keys()
            .map(|id| Object::Reference(*id))
            .collect::<Vec<_>>(),
    );
    joined.objects.insert(tree_id, Object::Dictionary(tree));
    let mut catalog = catalog.as_dict()?.clone();
    catalog.set("Pages", tree_id);
    catalog.remove(b"Outlines");
    joined
        .objects
        .insert(catalog_id, Object::Dictionary(catalog));
    joined.trailer.set("Root", catalog_id);
    joined.max_id = joined.objects.keys().map(|(id, _)| *id).max().unwrap_or(0);
    joined.renumber_objects();
    joined.compress();

    let mut out = Vec::new();
    joined.save_to(&mut out)?;
    Ok(out)
}
