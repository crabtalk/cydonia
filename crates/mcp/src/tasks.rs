//! Session turns as tasks, for a client on the tasks extension
//! (`io.modelcontextprotocol/tasks`).
//!
//! A call that sets a session turn going is answered with a task, and the task
//! ends when the session settles, with what `session_wait` would have
//! answered. Tasks are held in memory and last as long as the app.

use crate::{
    proto::Error,
    rail::{self, Change},
    tool::{Outcome, Turn},
    tools::session,
};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

/// The extension's identifier, in capabilities.
pub const EXTENSION: &str = "io.modelcontextprotocol/tasks";

/// How often a client is asked to poll.
const POLL_MS: u64 = 2000;

/// How long one wait on the window lasts before it is asked again.
const WAIT: Duration = Duration::from_secs(600);

#[derive(Default, Clone)]
pub struct Tasks {
    held: Arc<Mutex<HashMap<String, Task>>>,
}

#[derive(Clone)]
struct Task {
    session: String,
    created: String,
    updated: String,
    state: State,
}

#[derive(Clone)]
enum State {
    Working,
    /// The `tools/call` result the turn ended with.
    Completed(Value),
    Cancelled,
}

impl Tasks {
    /// Hold a task for `turn`, and wait on its session until it settles.
    /// `result` turns what the session settled on into a `tools/call` result.
    /// Answers the `CreateTaskResult`; the task is held before it is answered.
    pub fn start(&self, turn: Turn, result: fn(Outcome) -> Value) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        let now = now();
        let task = Task {
            session: turn.session.clone(),
            created: now.clone(),
            updated: now,
            state: State::Working,
        };
        let created = task.wire(&id, "task");
        self.lock().insert(id.clone(), task);
        let tasks = self.clone();
        std::thread::spawn(move || {
            let outcome = loop {
                match rail::wait(turn.session.clone(), WAIT) {
                    Ok(None) => continue,
                    Ok(Some(settled)) => break Ok(session::answered(&turn.number, &settled)),
                    Err(trouble) => break Err(trouble),
                }
            };
            tasks.settle(&id, result(outcome));
        });
        created
    }

    /// `tasks/get`.
    pub fn get(&self, params: Option<&Value>) -> Result<Value, Error> {
        let (id, task) = self.named(params)?;
        Ok(task.wire(&id, "complete"))
    }

    /// `tasks/update`. No task asks for input, so there is nothing to apply.
    pub fn update(&self, params: Option<&Value>) -> Result<Value, Error> {
        self.named(params)?;
        Ok(json!({}))
    }

    /// `tasks/cancel`: the session's turn is cancelled, and the task says so.
    pub fn cancel(&self, params: Option<&Value>) -> Result<Value, Error> {
        let (id, task) = self.named(params)?;
        if let State::Working = task.state {
            if let Some(task) = self.lock().get_mut(&id) {
                task.state = State::Cancelled;
                task.updated = now();
            }
            let _ = rail::ask(Change::Cancel {
                session: task.session,
            });
        }
        Ok(json!({}))
    }

    fn settle(&self, id: &str, result: Value) {
        if let Some(task) = self.lock().get_mut(id)
            && let State::Working = task.state
        {
            task.state = State::Completed(result);
            task.updated = now();
        }
    }

    fn named(&self, params: Option<&Value>) -> Result<(String, Task), Error> {
        let id = params
            .and_then(|params| params.get("taskId"))
            .and_then(Value::as_str)
            .ok_or_else(|| Error::invalid_params("taskId is required, as a string"))?;
        let task = self
            .lock()
            .get(id)
            .cloned()
            .ok_or_else(|| Error::invalid_params(format!("no task {id}")))?;
        Ok((id.to_owned(), task))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Task>> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Task {
    /// The task as it goes out, under `result_type`: `task` when it is made,
    /// `complete` when it is asked after.
    fn wire(&self, id: &str, result_type: &str) -> Value {
        let mut wire = json!({
            "resultType": result_type,
            "taskId": id,
            "createdAt": self.created,
            "lastUpdatedAt": self.updated,
            "ttlMs": null,
            "pollIntervalMs": POLL_MS,
        });
        let (status, message) = match &self.state {
            State::Working => ("working", "The session is working on the message."),
            State::Completed(result) => {
                wire["result"] = result.clone();
                ("completed", "The session's turn ended.")
            }
            State::Cancelled => ("cancelled", "The session's turn was cancelled."),
        };
        wire["status"] = json!(status);
        wire["statusMessage"] = json!(message);
        wire
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}
