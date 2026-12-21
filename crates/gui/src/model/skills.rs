//! The skills the configured agents read from disk, as the runtime last
//! scanned them. Held by the workspace, scanned when asked for rather than
//! watched.

use crate::model::{host::Host, project::Machine};
use bezel::gpui::{Context, SharedString};
use protocol::{file::Event, files};
use skills::{Harness, Skill};
use std::path::PathBuf;

#[derive(Default)]
pub struct Skills {
    /// As the last scan found them, by agent and then by name.
    pub list: Vec<Skill>,
    /// Why the last switch was not written, until the next one is.
    pub error: Option<SharedString>,
}

impl Skills {
    /// Scan the roots of each of `harnesses` over `projects`, and list what
    /// is found in place of what was.
    pub fn scan(
        &mut self,
        harnesses: Vec<Harness>,
        projects: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let scanned = Host::ask(cx, Machine::Local, move |ticket| files::Request::skills {
            harnesses,
            projects,
            ticket,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Event::Skills { skills, .. }) = scanned.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.list = skills;
                cx.notify();
            });
        })
        .detach();
    }

    /// Switch `skill` on or off in its agent's settings, and list it so once
    /// that is written.
    pub fn set_enabled(&mut self, skill: Skill, on: bool, cx: &mut Context<Self>) {
        let switching = skill.clone();
        let written = Host::ask(cx, Machine::Local, move |ticket| {
            files::Request::switch_skill {
                skill: switching,
                on,
                ticket,
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Event::Switched { result, .. }) = written.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.error = None;
                        for listed in &mut this.list {
                            if listed.harness == skill.harness && listed.path == skill.path {
                                listed.enabled = on;
                            }
                        }
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
