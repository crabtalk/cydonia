//! The calls on the runtime's services, each dispatched to what answers it.

use crate::Runtime;
use cupola::Service;
use protocol::{
    agents, apps, articles, boards, canvases, designs, files, films, projects, sessions, tables,
};

/// What a call `R` is answered with.
pub type Response<R> = <<R as Answer>::Service as Service>::Response;

/// A call on one of the runtime's services.
pub trait Answer: Sized {
    type Service: Service<Request = Self>;

    fn answer(self, runtime: &mut Runtime) -> Response<Self>;
}

impl Runtime {
    /// Answer `request`. What it changed waits in the outbox.
    pub fn answer<R: Answer>(&mut self, request: R) -> Response<R> {
        request.answer(self)
    }
}

impl Answer for sessions::Request {
    type Service = sessions::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        sessions::dispatch(runtime, self)
    }
}

impl Answer for agents::Request {
    type Service = agents::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        agents::dispatch(runtime, self)
    }
}

impl Answer for projects::Request {
    type Service = projects::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        projects::dispatch(runtime, self)
    }
}

impl Answer for tables::Request {
    type Service = tables::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        tables::dispatch(&mut runtime.tables(), self)
    }
}

impl Answer for files::Request {
    type Service = files::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        files::dispatch(runtime, self)
    }
}

impl Answer for apps::Request {
    type Service = apps::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        apps::dispatch(runtime, self)
    }
}

impl Answer for articles::Request {
    type Service = articles::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        articles::dispatch(&mut *runtime.articles(), self)
    }
}

impl Answer for boards::Request {
    type Service = boards::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        boards::dispatch(&mut *runtime.boards(), self)
    }
}

impl Answer for canvases::Request {
    type Service = canvases::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        canvases::dispatch(&mut *runtime.canvases(), self)
    }
}

impl Answer for designs::Request {
    type Service = designs::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        designs::dispatch(&mut *runtime.designs(), self)
    }
}

impl Answer for films::Request {
    type Service = films::Service;

    fn answer(self, runtime: &mut Runtime) -> Response<Self> {
        films::dispatch(&mut *runtime.films(), self)
    }
}
