mod curves;
mod decode;
mod switch_inspect;

pub use curves::{BoolTrack, TmfcKeyframe, TmfcTrack};
pub(super) use decode::{TimelineApplySpec, apply_timeline};
pub use switch_inspect::{TimelineNameKind, TimelineSlotSummary, inspect_timeline_slot};
