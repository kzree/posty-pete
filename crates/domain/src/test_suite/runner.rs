//! What every kind of run shares: the snapshot requests resolve against,
//! and stopping a run from its handle.

use std::{future::Future, pin::pin, sync::Arc};

use futures::{
    channel::oneshot,
    future::{Either, select},
};
use uuid::Uuid;

use super::RequestRef;
use crate::{
    collection::Collection, environment::Environment, environment_selection::EnvironmentSelection,
    request::Request, variables::Lookup,
};

/// What steps resolve against, as it was when the run started.
#[derive(Clone, Debug, Default)]
pub struct RunContext {
    pub collections: Vec<Arc<Collection>>,
    pub shared: Vec<Arc<Environment>>,
    /// Each collection's active environment.
    pub selection: EnvironmentSelection,
    pub environment: Option<EnvironmentOverride>,
}

/// Runs a collection's requests with `environment_id` (`None`: no
/// environment) instead of its active environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvironmentOverride {
    pub collection_id: Uuid,
    pub environment_id: Option<Uuid>,
}

/// Cancelling or dropping it stops the run: the request in flight is
/// aborted and [`RunEvent::Cancelled`](super::RunEvent::Cancelled) is the
/// last event, unless the run already ended with
/// [`RunEvent::Finished`](super::RunEvent::Finished) or
/// [`RunEvent::DataFileFailed`](super::RunEvent::DataFileFailed).
/// `Cancelled` can come without `Started` if the data file was still
/// loading.
pub struct RunHandle {
    _cancel: oneshot::Sender<()>,
}

impl RunHandle {
    pub fn cancel(self) {}

    /// The handle and what the run watches for cancelling.
    pub(super) fn new() -> (Self, oneshot::Receiver<()>) {
        let (cancel_tx, cancel) = oneshot::channel();
        (Self { _cancel: cancel_tx }, cancel)
    }
}

impl RunContext {
    /// The saved request's name and what sending it from the editor would
    /// send, with `variables` on top. `None` if it was deleted.
    pub fn resolve(
        &self,
        reference: RequestRef,
        variables: &impl Lookup,
    ) -> Option<(&str, Request)> {
        let (collection, saved) = reference.find(&self.collections)?;
        let environment = match self.environment {
            Some(o) if o.collection_id == collection.id => o.environment_id,
            _ => self.selection.active_environment(collection),
        };
        let layers = collection.layers(environment, &self.shared);
        let request = saved
            .request
            .clone()
            .resolved_with_overrides(&layers, variables);
        Some((&saved.name, request))
    }
}

/// Whether the handle was cancelled or dropped.
pub(super) fn cancelled(cancel: &mut oneshot::Receiver<()>) -> bool {
    !matches!(cancel.try_recv(), Ok(None))
}

/// `None` if the handle was cancelled or dropped first; `future` is dropped.
pub(super) async fn until_cancelled<F: Future>(
    future: F,
    cancel: &mut oneshot::Receiver<()>,
) -> Option<F::Output> {
    match select(pin!(future), cancel).await {
        Either::Left((output, _)) => Some(output),
        Either::Right(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{collection::SavedRequest, request::KeyValue, test_suite::RunVariables};

    fn row(key: &str, value: &str) -> KeyValue {
        KeyValue {
            enabled: true,
            key: key.into(),
            value: value.into(),
        }
    }

    fn context(collection: Collection) -> RunContext {
        RunContext {
            collections: vec![Arc::new(collection)],
            ..RunContext::default()
        }
    }

    #[test]
    fn resolve_uses_the_active_environment_or_the_override_with_run_variables_on_top() {
        let mut own = Collection::new("API");
        own.variables = vec![row("host", "collection"), row("id", "1")];
        let mut staging = Environment::new("Staging");
        staging.variables = vec![row("host", "staging")];
        let mut production = Environment::new("Production");
        production.variables = vec![row("host", "production")];
        let (staging_id, production_id) = (staging.id, production.id);
        own.environments = vec![staging, production];
        let saved = SavedRequest::new(
            "Get",
            Request {
                url: "https://{{host}}/{{id}}".into(),
                ..Request::default()
            },
        );
        let reference = RequestRef {
            collection_id: own.id,
            request_id: saved.id,
        };
        own.items.push(crate::collection::Item::Request(saved));
        let own_id = own.id;
        let mut context = context(own);
        let none = RunVariables::new();
        let url = |context: &RunContext, variables: &RunVariables| {
            let (name, request) = context.resolve(reference, variables).unwrap();
            assert_eq!(name, "Get");
            request.url
        };

        assert_eq!(url(&context, &none), "https://collection/1");
        context
            .selection
            .set_active_environment(own_id, Some(staging_id));
        assert_eq!(url(&context, &none), "https://staging/1");

        context.environment = Some(EnvironmentOverride {
            collection_id: own_id,
            environment_id: Some(production_id),
        });
        assert_eq!(url(&context, &none), "https://production/1");
        context.environment = Some(EnvironmentOverride {
            collection_id: own_id,
            environment_id: None,
        });
        assert_eq!(url(&context, &none), "https://collection/1");
        context.environment = Some(EnvironmentOverride {
            collection_id: Uuid::new_v4(),
            environment_id: Some(production_id),
        });
        assert_eq!(url(&context, &none), "https://staging/1");

        let run = RunVariables::from([("host".into(), "run".into())]);
        assert_eq!(url(&context, &run), "https://run/1");

        let deleted = RequestRef {
            request_id: Uuid::new_v4(),
            ..reference
        };
        assert!(context.resolve(deleted, &none).is_none());
    }
}
