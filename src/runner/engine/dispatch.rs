//! Calling exports and delivering events and requests, and the settling that ends
//! every operation.

use rquickjs::{CatchResultExt, Context, Ctx, Value as JsValue};

use crate::contract::{JsArgs, JsDecode, JsEncode, ScriptExport};
use crate::error::EngineError;
use crate::types::{Emission, ScriptId};

use super::super::errors::{caught_js_error, decode_returned, js_error};
use super::super::host_fn;
use super::super::source_locations::in_typescript;
use super::super::tasks::{RequestGuard, ScriptTask};
use super::delivery::Audience;
use super::faults::{drain_jobs, finish_promise};
use super::invoke::invoke;
use super::{Engine, EngineScript};

/// How a thrown `null` is described: QuickJS throws it when it runs out of memory while
/// already handling an out of memory. Built without its assertions, the same failure
/// surfaces as an exception with no message at all.
pub(super) const NULL_EXCEPTION: &str = "non-error exception: Null";

impl Engine {
    /// Calls one exported function. Arguments encode through [`JsArgs`] (a tuple, a
    /// `Vec` or a slice) and the result decodes through [`JsDecode`], natively on both
    /// sides; `call::<serde_json::Value>(id, name, vec![json])` keeps a JSON-shaped API.
    /// An `async` export resolves before its value is decoded.
    pub fn call<R: JsDecode>(
        &self,
        script_id: &str,
        function: &str,
        args: impl JsArgs,
    ) -> Result<R, EngineError> {
        let (script_id, script) = self.script_entry(script_id)?;
        self.run_in_script(script, |ctx| {
            let result = self.call_export(&ctx, script, script_id, function, &args);
            self.explain_quota(
                script_id,
                script,
                || format!("function `{function}`"),
                result,
            )
        })
    }

    /// The body of [`Engine::call`], run in the context of `script`.
    fn call_export<'js, R: JsDecode>(
        &self,
        ctx: &Ctx<'js>,
        script: &EngineScript,
        script_id: &str,
        function: &str,
        args: &impl JsArgs,
    ) -> Result<R, EngineError> {
        let export = script.export(&self.shared.export_atoms, ctx, script_id, function)?;
        let returned = invoke(ctx, &export, args)?;
        // A number, a boolean or nothing owns no memory: read it where it is.
        if let Some(value) = R::decode_scalar(returned) {
            return Ok(value);
        }
        // SAFETY: `returned` is an owned value of `ctx`, which the wrapper releases.
        let returned = unsafe { JsValue::from_raw(ctx.clone(), returned) };
        let value = self.await_returned(ctx, returned, || {
            format!("function `{function}` of script `{script_id}`")
        })?;
        decode_returned(ctx, value)
    }

    /// Calls the export declared by `E`, like [`Engine::call`], with its name, argument
    /// list and result type taken from the [`ScriptExport`] so that none can be misspelled
    /// or mistyped at the call.
    pub fn call_typed<E: ScriptExport>(
        &self,
        script_id: &str,
        args: E::Args,
    ) -> Result<E::Output, EngineError> {
        self.call(script_id, E::NAME, args)
    }

    /// Delivers one event to every handler registered for it, script by script in load
    /// order; returns the number of scripts that had at least one handler. A throwing
    /// handler does not stop the others: every handler runs, then the first error is
    /// returned. An interrupt or an exhausted execution budget does stop them: no
    /// handler is entered after it. The payload is encoded once per script with
    /// handlers and shared by all of that script's handlers. Scripts that never
    /// registered a handler for `event` cost a set lookup. To know which script
    /// failed, use [`emit_report`](Self::emit_report), or [`emit_to`](Self::emit_to)
    /// for one script.
    pub fn emit<P: JsEncode + ?Sized>(
        &self,
        event: &str,
        payload: &P,
    ) -> Result<usize, EngineError> {
        let audience = self.everyone_listening_to(event);
        let emission = self.run_audience(&audience, event, payload, false, |_, _, _| Ok(()));
        self.first_failure(emission)
    }

    /// Delivers one event like [`Engine::emit`], and reports what it did to each script:
    /// how many it reached, the first error of every script whose handlers failed, and
    /// the errors no script owns. It never fails as a whole, so a host that disables
    /// the scripts that fail (or counts their failures) reads them all from one
    /// emission.
    pub fn emit_report<P: JsEncode + ?Sized>(&self, event: &str, payload: &P) -> Emission {
        let audience = self.everyone_listening_to(event);
        let mut emission = self.run_audience(&audience, event, payload, false, |_, _, _| Ok(()));
        if emission.delivered > 0
            && self.execution.interrupt_requested()
            && emission.unattributed.is_none()
        {
            emission.unattributed = Some(EngineError::Interrupted);
        }
        emission
    }

    /// Delivers one event to the handlers of one script only, like [`Engine::emit`]: every
    /// handler of the script runs even after one throws, and the first error is
    /// returned, so a failure is the script's by construction. Returns `1` if the script
    /// had a handler for `event`, `0` if it had none or is quarantined; an error if it is
    /// not loaded.
    pub fn emit_to<P: JsEncode + ?Sized>(
        &self,
        script_id: &str,
        event: &str,
        payload: &P,
    ) -> Result<usize, EngineError> {
        let audience = self.script_listening_to(script_id, event)?;
        let emission = self.run_audience(&audience, event, payload, false, |_, _, _| Ok(()));
        self.first_failure(emission)
    }

    /// Delivers one event like [`Engine::emit`] and returns what every handler returned,
    /// with the id of its script, in delivery order: scripts in load order, handlers in
    /// registration order. An `async` handler's Promise is awaited first, running
    /// script Promise jobs only. Every handler runs even after one fails, a throw, a
    /// rejection or a reply that does not decode as `R`; the first error is returned.
    /// An interrupt or an exhausted execution budget stops delivery, as for `emit`.
    /// Register the event with
    /// [`request`](crate::InMemoryHostContractRegistry::request) so the
    /// generated TypeScript types the handlers' reply.
    pub fn request<P: JsEncode + ?Sized, R: JsDecode>(
        &self,
        event: &str,
        payload: &P,
    ) -> Result<Vec<(ScriptId, R)>, EngineError> {
        let audience = self.everyone_listening_to(event);
        self.request_audience(&audience, event, payload)
    }

    /// Delivers one event like [`Engine::request`], to the handlers of one script only,
    /// and returns their replies in registration order. The script not being loaded is
    /// an error; having no handler for `event`, or being quarantined, is an empty list.
    pub fn request_to<P: JsEncode + ?Sized, R: JsDecode>(
        &self,
        script_id: &str,
        event: &str,
        payload: &P,
    ) -> Result<Vec<R>, EngineError> {
        let audience = self.script_listening_to(script_id, event)?;
        let replies = self.request_audience(&audience, event, payload)?;
        Ok(replies.into_iter().map(|(_, reply)| reply).collect())
    }

    fn request_audience<P: JsEncode + ?Sized, R: JsDecode>(
        &self,
        audience: &Audience,
        event: &str,
        payload: &P,
    ) -> Result<Vec<(ScriptId, R)>, EngineError> {
        let mut replies = Vec::new();
        let emission = self.run_audience(
            audience,
            event,
            payload,
            true,
            |script_id, ctx, returned| {
                let value = self.await_returned(ctx, returned, || {
                    format!("a `{event}` handler of script `{script_id}`")
                })?;
                let reply = decode_returned(ctx, value)?;
                replies.push((script_id.clone(), reply));
                Ok(())
            },
        );
        self.first_failure(emission)?;
        Ok(replies)
    }

    /// Awaits a Promise a script returned to the host, from an export or a request
    /// handler, by running the job queue; `what` names the function in the error of a
    /// Promise that cannot settle. Its rejection is the error, so it is not also
    /// reported as unhandled.
    fn await_returned<'js>(
        &self,
        ctx: &Ctx<'js>,
        returned: JsValue<'js>,
        what: impl FnOnce() -> String,
    ) -> Result<JsValue<'js>, EngineError> {
        let Some(promise) = returned.as_promise() else {
            return Ok(returned);
        };
        let settled = finish_promise::<JsValue<'_>>(promise).catch(ctx);
        self.rejections.forget(ctx, &returned);
        settled.map_err(|error| match error {
            rquickjs::CaughtError::Error(rquickjs::Error::WouldBlock) => EngineError::Execution {
                details: format!(
                    "{} returned a Promise that never settles: only script Promise jobs run on an Engine",
                    what()
                ),
            },
            error => caught_js_error(error),
        })
    }

    /// Runs `body` in the context of `script`, as an operation of its own: under the
    /// script's quota charge and a budget of its own, then settling the Promise jobs it
    /// queued, and judging the outcome.
    pub(super) fn run_in_script<T>(
        &self,
        script: &EngineScript,
        body: impl FnOnce(Ctx<'_>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let _charge = self.charge_to(script);
        let _budget = self.budget();
        let result = script.context.with(body);
        self.attribute_stop(self.settle(result))
    }

    /// Runs every job left in the queue, for all scripts, then reports in order: the
    /// operation's own error, a job that threw, a Promise rejection nobody handled,
    /// with its locations pointing at the TypeScript source. Runs even when the
    /// operation failed, so nothing leaks into the next one.
    pub(super) fn settle<T>(&self, result: Result<T, EngineError>) -> Result<T, EngineError> {
        let mut job_error = self.drain_queue().err();
        self.harvest_tasks();
        let unhandled = self.rejections.take();
        if self.execution.budget_expired() {
            // Whatever a job threw, it was stopped: the budget is what the host must hear.
            job_error = Some(self.budget_exceeded());
        }
        // A host function that panicked cannot unwind through QuickJS: the panic waited,
        // beyond reach of a script's `catch`, for the operation to end.
        host_fn::resume_panic();
        let value = result.map_err(|error| self.reported(error))?;
        match job_error.or(unhandled) {
            Some(error) => Err(self.reported(error)),
            None => Ok(value),
        }
    }

    /// Runs every pending job of the runtime and returns the first error one threw.
    fn drain_queue(&self) -> Result<(), EngineError> {
        // Asking is cheaper than entering a context, and most operations queue no job.
        if !self.runtime.is_job_pending() {
            return Ok(());
        }
        // The queue belongs to the runtime: any context reaches it. A first load that
        // failed leaves jobs and no script.
        let context = match self.scripts.values().next() {
            Some(script) => script.context.clone(),
            None => Context::base(&self.runtime).map_err(js_error)?,
        };
        context.with(|ctx| drain_jobs(&ctx))
    }

    /// Polls the scripts' deferred tasks; one comparison when none is waiting.
    #[inline]
    fn harvest_tasks(&self) {
        if self.scheduling.active_tasks.get() != 0 {
            self.poll_tasks();
        }
    }

    fn poll_tasks(&self) {
        for script in self.scripts.values() {
            let mut tasks = script.tasks.borrow_mut();
            if !tasks.is_empty() {
                let _charge = self.charge_to(script);
                let before = tasks.len();
                script.context.with(|ctx| {
                    tasks.retain_mut(|task| !task.poll(&ctx, &self.rejections, &self.module_store));
                });
                self.release_tasks(before - tasks.len());
            }
            script
                .request_guards
                .borrow_mut()
                .retain(RequestGuard::is_pending);
        }
    }

    /// Keeps `task`, which `script` left waiting, and counts it: the one way a task joins
    /// `script.tasks`, so that the count settling reads is the number of tasks held.
    pub(super) fn adopt_task(&self, script: &EngineScript, task: ScriptTask) {
        script.tasks.borrow_mut().push(task);
        self.scheduling
            .active_tasks
            .set(self.scheduling.active_tasks.get() + 1);
    }

    /// Counts `count` tasks as gone: the one way the count goes down, for tasks that
    /// finished or were dropped with their script.
    pub(super) fn release_tasks(&self, count: usize) {
        let active = self.scheduling.active_tasks.get();
        // A bug here is the module's, not the host's. The count is not asserted while
        // unwinding, so it never hides the panic in flight.
        assert!(
            count <= active || std::thread::panicking(),
            "{count} tasks released of the {active} counted"
        );
        self.scheduling
            .active_tasks
            .set(active.saturating_sub(count));
    }

    /// An error as the host sees it: TypeScript locations, and an out of memory QuickJS
    /// could not word (it threw nothing, or `null`) said as such.
    pub(super) fn reported(&self, error: EngineError) -> EngineError {
        if self.is_silent_out_of_memory(&error) {
            return EngineError::OutOfMemory;
        }
        in_typescript(error, &self.module_store)
    }

    fn budget_exceeded(&self) -> EngineError {
        EngineError::BudgetExceeded {
            timeout: self.execution_timeout,
        }
    }

    /// Reports an operation that failed because it was stopped as the stop: after an
    /// [`InterruptHandle`] request, [`EngineError::Interrupted`]; when an interrupt check
    /// found its budget used up, [`EngineError::BudgetExceeded`], rather than the QuickJS
    /// interrupt exception either way. A [`EngineError::Fault`] already says whose budget.
    pub(super) fn attribute_stop<T>(
        &self,
        result: Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        match result {
            Err(_) if self.execution.interrupt_requested() => Err(EngineError::Interrupted),
            Err(EngineError::Execution { .. }) if self.execution.slice_expired() => {
                Err(self.budget_exceeded())
            }
            result => result,
        }
    }
}
