use std::cell::Cell;
use std::fmt;
use std::path::Path;

use super::redact::bounded_format;
use anyhow::Result;

thread_local! { static CURRENT: Cell<Option<&'static str>> = const { Cell::new(None) }; }

#[derive(Debug)]
struct Failure {
    original: anyhow::Error,
    name: &'static str,
    path: Option<String>,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.original)
    }
}

impl std::error::Error for Failure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.original.source()
    }
}

struct Scope(Option<&'static str>);
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

pub(super) fn current() -> &'static str {
    CURRENT
        .try_with(Cell::get)
        .ok()
        .flatten()
        .unwrap_or("unknown")
}

pub(super) fn failure_site(err: &anyhow::Error) -> (&'static str, Option<&str>) {
    err.downcast_ref::<Failure>()
        .map_or(("unknown", None), |f| (f.name, f.path.as_deref()))
}

pub(crate) fn original_error(err: &anyhow::Error) -> &anyhow::Error {
    err.downcast_ref::<Failure>()
        .map_or(err, |failure| &failure.original)
}

// Preserve the original anyhow backtrace and its stderr formatting, including
// context that callers added after the failing operation returned.
pub(super) fn into_original(err: anyhow::Error) -> anyhow::Error {
    if !err.is::<Failure>() {
        return err;
    }
    let outer: Vec<String> = err
        .chain()
        .take_while(|cause| !cause.is::<Failure>())
        .map(ToString::to_string)
        .collect();
    match err.downcast::<Failure>() {
        Ok(failure) => outer
            .into_iter()
            .rev()
            .fold(failure.original, |error, context| error.context(context)),
        Err(original) => original,
    }
}

pub(super) fn enter(name: &'static str) -> Option<&'static str> {
    CURRENT.replace(Some(name))
}

pub(super) fn exit(previous: Option<&'static str>) {
    CURRENT.set(previous);
}

pub(super) fn wrap_err(name: &'static str, original: anyhow::Error) -> anyhow::Error {
    if original.is::<Failure>() {
        original
    } else {
        anyhow::Error::new(Failure {
            original,
            name,
            path: None,
        })
    }
}

pub(crate) fn operation<T>(name: &'static str, task: impl FnOnce() -> Result<T>) -> Result<T> {
    scoped(name, None, task)
}

pub(crate) fn operation_path<T>(
    name: &'static str,
    path: &Path,
    task: impl FnOnce() -> Result<T>,
) -> Result<T> {
    scoped(name, Some(path), task)
}

fn scoped<T>(
    name: &'static str,
    path: Option<&Path>,
    task: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let _scope = Scope(CURRENT.replace(Some(name)));
    task().map_err(|original| {
        if original.is::<Failure>() {
            original
        } else {
            anyhow::Error::new(Failure {
                original,
                name,
                path: path.map(|p| bounded_format(format_args!("{}", p.display()), 4096)),
            })
        }
    })
}
