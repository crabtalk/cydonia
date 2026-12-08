#[path = "../build/bundle.rs"]
mod build;

use std::fs;
use tempfile::TempDir;

struct Scratch(TempDir);

impl Scratch {
    fn new(name: &str) -> Self {
        Self(
            tempfile::Builder::new()
                .prefix(&format!("cydonia-resources-{name}-"))
                .tempdir()
                .unwrap(),
        )
    }

    fn resource(&self, folder: &str, content: &str) {
        fs::write(self.0.path().join(format!("{folder}.md")), content).unwrap();
    }
}

#[test]
fn new_folders_are_discovered_with_yaml_metadata_and_stable_order() {
    let scratch = Scratch::new("discovery");
    scratch.resource(
        "z-last",
        "---\nname: z-last\ndescription: >-\n  A folded\n  description.\n---\nUse this.\n",
    );
    scratch.resource(
        "a-first",
        "---\nname: a-first\ndescription: 'Quoted: description'\n---\nKeep \\\"literal\\\" text.\n",
    );
    let generated = build::generate(scratch.0.path()).unwrap();
    assert!(generated.find("a-first").unwrap() < generated.find("z-last").unwrap());
    assert!(generated.contains("A folded description."));
    assert!(generated.contains("Quoted: description"));
    assert_eq!(generated, build::generate(scratch.0.path()).unwrap());
}

#[test]
fn invalid_metadata_fails_the_build() {
    let scratch = Scratch::new("invalid");
    for content in [
        "No frontmatter",
        "---\nname: example\n---\nBody",
        "---\nname: different\ndescription: Example\n---\nBody",
        "---\nname: example\ndescription: ''\n---\nBody",
        "---\nname: example\ndescription: Example\n---\n",
    ] {
        scratch.resource("example", content);
        assert!(build::generate(scratch.0.path()).is_err(), "{content}");
    }
}
