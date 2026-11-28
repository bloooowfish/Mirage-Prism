use std::backtrace::Backtrace;
use std::cell::Cell;
use std::panic::{PanicHookInfo, set_hook, take_hook};
use std::sync::Weak;

use super::redact::{RedactionConfig, bounded_format};
use super::{Runtime, SyncKind, operation};

thread_local! { static IN_HOOK: Cell<bool> = const { Cell::new(false) }; }

pub(super) fn install(rt: Weak<Runtime>) {
    let previous = take_hook();
    set_hook(Box::new(move |info| {
        if IN_HOOK.try_with(|v| v.replace(true)).ok() == Some(false) {
            if let Some(rt) = rt.upgrade() {
                record_panic(&rt, info);
            }
            let _ = IN_HOOK.try_with(|v| v.set(false));
        }
        previous(info);
    }));
}

fn record_panic(rt: &Runtime, info: &PanicHookInfo<'_>) {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("unnamed");
    let location = info.location().map_or_else(
        || "unknown".to_string(),
        |loc| {
            bounded_format(
                format_args!("{}:{}:{}", loc.file(), loc.line(), loc.column()),
                4096,
            )
        },
    );
    let header = rt.header("panic", operation::current());
    let stack = Backtrace::force_capture();
    let record = format_panic_record(&rt.redact, &header, name, thread.id(), &location, &stack);
    let saved = rt.independent(SyncKind::Panic, &record).is_ok();
    tracing::error!(target: "mirage_prism::panic", operation = operation::current(), saved,
        "Thread panicked");
}

pub(super) fn format_panic_record(
    redact: &RedactionConfig,
    header: &str,
    thread_name: &str,
    thread_id: std::thread::ThreadId,
    location: &str,
    backtrace: &impl std::fmt::Display,
) -> String {
    let thread_name = bounded_format(format_args!("{thread_name:?}"), 4096);
    let stack = bounded_format(format_args!("{backtrace}"), 480 * 1024);
    // Payloads may originate in asset parsers or user data.
    let record = format!(
        "{header}thread={thread_name} thread_id={thread_id:?} location={location:?}\npayload=[omitted]\nbacktrace:\n{stack}"
    );
    redact.bounded_record(&record, super::SYNC_LIMIT)
}
