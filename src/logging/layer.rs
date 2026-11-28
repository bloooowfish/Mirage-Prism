use std::fmt::{self, Write as _};
use std::sync::Arc;

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

use super::async_writer::BoundedAsyncWriter;
use super::redact::{EVENT_LIMIT, LimitedText, RedactionConfig, bounded_format};

const FORMAT_LIMIT: usize = 2 * EVENT_LIMIT;

pub(super) struct EventLayer {
    writer: Arc<BoundedAsyncWriter>,
    redaction: Arc<RedactionConfig>,
    session: String,
}

impl EventLayer {
    pub(super) fn new(
        writer: Arc<BoundedAsyncWriter>,
        redaction: Arc<RedactionConfig>,
        session: String,
    ) -> Self {
        Self {
            writer,
            redaction,
            session,
        }
    }
}

impl<S: Subscriber> Layer<S> for EventLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        self.writer
            .send(format_event(event, &self.redaction, &self.session));
    }
}

fn app_target(target: &str) -> bool {
    matches!(
        target.strip_prefix("mirage_prism::"),
        Some(
            "startup"
                | "assets::sqpack"
                | "catalog"
                | "scene"
                | "renderer::d3d11"
                | "renderer::recovery"
                | "editor::io"
                | "editor::commands"
                | "window"
                | "panic"
        )
    )
}

fn identity_field(name: &str) -> bool {
    matches!(
        name,
        "event"
            | "operation"
            | "error_kind"
            | "field"
            | "phase"
            | "stage"
            | "mode"
            | "build_id"
            | "version"
            | "profile"
            | "trigger_source"
            | "incident_id"
    )
}

fn text_field(name: &str) -> bool {
    identity_field(name)
        || matches!(
            name,
            "message"
                | "path"
                | "os"
                | "arch"
                | "locale"
                | "game_version"
                | "language"
                | "requested_language"
                | "languages"
                | "adapter"
                | "feature_level"
                | "reason"
                | "serde_category"
                | "category"
        )
}

fn format_event(event: &Event<'_>, config: &RedactionConfig, session: &str) -> String {
    let metadata = event.metadata();
    let is_app = app_target(metadata.target());
    // Reviewed external schema: the SqPack dependency's path is a file path.
    // Other dependencies can use the same field name for arbitrary input.
    let external_path = matches!(
        metadata.target(),
        "physis::sqpack" | "physis::resource::sqpack"
    );
    let target = if is_app || external_path {
        metadata.target()
    } else {
        "external"
    };
    let mut output = LimitedText::new(EVENT_LIMIT - 1);
    let _ = write!(
        output,
        "utc_ms={} level={} target={target} session_id={session}",
        super::utc_millis(),
        metadata.level()
    );
    if !is_app {
        let _ = output.write_str(" event=external_event");
        if !external_path {
            return output.finish_line();
        }
    }
    let mut fields = EventFields {
        output: &mut output,
        config,
        is_app,
        identity: true,
    };
    // Preserve operation and identity even when an optional field exceeds the record budget.
    event.record(&mut fields);
    fields.identity = false;
    event.record(&mut fields);
    output.finish_line()
}

struct OneLine<'a>(&'a mut LimitedText);

impl fmt::Write for OneLine<'_> {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        let mut start = 0;
        for (index, c) in value.char_indices().filter(|(_, c)| c.is_control()) {
            self.0.write_str(&value[start..index])?;
            match c {
                '\n' => self.0.write_str("\\n")?,
                '\r' => self.0.write_str("\\r")?,
                '\t' => self.0.write_str("\\t")?,
                other => write!(self.0, "\\u{{{:x}}}", other as u32)?,
            }
            start = index + c.len_utf8();
        }
        self.0.write_str(&value[start..])
    }
}

struct EventFields<'a> {
    output: &'a mut LimitedText,
    config: &'a RedactionConfig,
    is_app: bool,
    identity: bool,
}

impl EventFields<'_> {
    fn wants(&self, field: &Field) -> bool {
        !self.output.overflowed
            && self.identity == identity_field(field.name())
            && (self.is_app || field.name() == "path")
    }

    fn integer(&mut self, field: &Field, value: impl fmt::Display) {
        if self.is_app && self.wants(field) {
            let _ = write!(self.output, " {}={value}", field.name());
        }
    }

    fn string(&mut self, field: &Field, value: &str) {
        if !self.wants(field) || !text_field(field.name()) {
            return;
        }
        let value = if value.len() > FORMAT_LIMIT {
            "[oversize]"
        } else {
            value
        };
        // A known external target still has to supply a plausible filesystem path.
        let unquoted = value.trim_matches('"');
        if !self.is_app
            && (!std::path::Path::new(unquoted).is_absolute()
                || unquoted.contains(char::is_control))
        {
            return;
        }
        let _ = write!(self.output, " {}=", field.name());
        self.config.scan(value, &mut OneLine(self.output));
    }
}

impl Visit for EventFields<'_> {
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.integer(field, value);
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.integer(field, value);
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.integer(field, value);
    }
    fn record_i128(&mut self, field: &Field, value: i128) {
        self.integer(field, value);
    }
    fn record_u128(&mut self, field: &Field, value: u128) {
        self.integer(field, value);
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.integer(field, value);
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.string(field, value);
    }
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if self.wants(field) && text_field(field.name()) {
            let value = bounded_format(format_args!("{value:?}"), FORMAT_LIMIT);
            self.string(field, &value);
        }
    }
}

#[cfg(test)]
mod tests;
