//! The controllers attached to the runtime — windows, on this machine or on
//! another — and the window services each answers: `browser`, `artboards`,
//! `frames`, `terminals` and `focus` in `cydonia-protocol`.
//!
//! A call goes to the controller that serves its service and was active most
//! recently. A controller that does not serve it is never asked; with none
//! that does, the call is refused.

use cupola::Service;
use futures::future::BoxFuture;
use std::{
    any::Any,
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

/// One answer of `S`, or why there is none.
pub type Answer<S> = BoxFuture<'static, Result<<S as Service>::Response, String>>;

type Call<S> = Arc<dyn Fn(<S as Service>::Request) -> Answer<S> + Send + Sync>;

/// A controller attached to the runtime; `protocol::windows` names it by its
/// id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Controller(pub u64);

/// Clones are the same controllers.
#[derive(Clone, Default)]
pub struct Windows {
    attached: Arc<Mutex<Attached>>,
}

#[derive(Default)]
struct Attached {
    controllers: Vec<Held>,
    /// The last controller id given, and the last activation stamp.
    next: u64,
    clock: u64,
}

struct Held {
    controller: Controller,
    /// When it was last active: higher is more recent.
    active: u64,
    /// A `Call<S>` per service it serves, by `S::NAME`.
    served: HashMap<&'static str, Box<dyn Any + Send + Sync>>,
}

impl Windows {
    /// Attach a controller serving nothing yet, as the most recently active.
    pub fn attach(&self) -> Controller {
        let mut attached = self.lock();
        attached.next += 1;
        let controller = Controller(attached.next);
        let active = attached.tick();
        attached.controllers.push(Held {
            controller,
            active,
            served: HashMap::new(),
        });
        controller
    }

    /// Let `controller` go, and every service it served with it.
    pub fn detach(&self, controller: Controller) {
        self.lock()
            .controllers
            .retain(|held| held.controller != controller);
    }

    /// The most recently active controller serving `S`.
    pub fn serving<S: Service>(&self) -> Option<Controller> {
        self.lock()
            .controllers
            .iter()
            .filter(|held| held.served.contains_key(S::NAME))
            .max_by_key(|held| held.active)
            .map(|held| held.controller)
    }

    pub fn attached(&self, controller: Controller) -> bool {
        self.lock().held(controller).is_some()
    }

    /// Make `controller` the most recently active.
    pub fn activate(&self, controller: Controller) {
        let mut attached = self.lock();
        let active = attached.tick();
        if let Some(held) = attached.held(controller) {
            held.active = active;
        }
    }

    /// Answer `S` for `controller` with `call`, in place of what answered it
    /// before. `call` is called on the thread making the request and must
    /// not block it.
    pub fn serve<S: Service>(
        &self,
        controller: Controller,
        call: impl Fn(S::Request) -> Answer<S> + Send + Sync + 'static,
    ) {
        let call: Call<S> = Arc::new(call);
        if let Some(held) = self.lock().held(controller) {
            held.served.insert(S::NAME, Box::new(call));
        }
    }

    /// Ask `request` of the most recently active controller serving `S`;
    /// refused where none does.
    pub fn call<S: Service>(&self, request: S::Request) -> Result<Answer<S>, String> {
        self.call_on::<S>(request).map(|(_, answer)| answer)
    }

    /// [`Self::call`], naming the controller asked.
    pub fn call_on<S: Service>(
        &self,
        request: S::Request,
    ) -> Result<(Controller, Answer<S>), String> {
        let call = {
            let attached = self.lock();
            attached
                .controllers
                .iter()
                .filter_map(|held| Some((held, held.served.get(S::NAME)?)))
                .max_by_key(|(held, _)| held.active)
                .and_then(|(held, call)| {
                    Some((held.controller, call.downcast_ref::<Call<S>>()?.clone()))
                })
        };
        match call {
            Some((controller, call)) => Ok((controller, call(request))),
            None => Err(format!("no cydonia window serves {}", S::NAME)),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Attached> {
        self.attached.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Attached {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn held(&mut self, controller: Controller) -> Option<&mut Held> {
        self.controllers
            .iter_mut()
            .find(|held| held.controller == controller)
    }
}
