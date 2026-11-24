use std::collections::{HashMap, HashSet};

use egui::{Rect, pos2};

pub const ATLAS_W: u32 = 2048;
pub const ATLAS_H: u32 = 1024;
pub const ICON_SIZE: u32 = 80;
pub const CELL_STRIDE: u32 = 82;
pub const COLS: u32 = 24;
pub const ROWS: u32 = 12;
pub const CAPACITY: usize = (COLS * ROWS) as usize;
pub const ICON_ATLAS_USER_ID: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconUploadOp {
    pub icon_id: u32,
    pub dst_px: [u32; 2],
    pub slot: u16,
}

#[derive(Clone, Copy, Debug)]
struct SlotEntry {
    icon_id: u32,
    last_used_frame: u64,
    seq: u64,
}

/// Pure-CPU paged LRU cache planner for the single `2048x1024` catalog icon atlas.
#[derive(Debug)]
pub struct IconAtlasCache {
    slots: Vec<Option<SlotEntry>>,
    resident: HashMap<u32, u16>,
    in_flight: HashMap<u32, u16>,
    pending_lifo: Vec<u32>,
    pending_set: HashSet<u32>,
    missing_icons: HashSet<u32>,
    access_seq: u64,
}

impl Default for IconAtlasCache {
    fn default() -> Self {
        Self::new()
    }
}

impl IconAtlasCache {
    pub fn new() -> Self {
        Self {
            slots: vec![None; CAPACITY],
            resident: HashMap::new(),
            in_flight: HashMap::new(),
            pending_lifo: Vec::new(),
            pending_set: HashSet::new(),
            missing_icons: HashSet::new(),
            access_seq: 0,
        }
    }

    /// Top-left pixel coordinate inside the atlas for `slot`, preserving a 1px transparent gutter.
    pub const fn slot_origin_px(slot: u16) -> [u32; 2] {
        let idx = slot as u32;
        let col = idx % COLS;
        let row = idx / COLS;
        [col * CELL_STRIDE + 1, row * CELL_STRIDE + 1]
    }

    /// Normalized UV rectangle for `slot` with a half-texel inset to prevent bilinear bleeding.
    pub fn slot_uv(slot: u16) -> Rect {
        let [x, y] = Self::slot_origin_px(slot);
        let u0 = (x as f32 + 0.5) / ATLAS_W as f32;
        let v0 = (y as f32 + 0.5) / ATLAS_H as f32;
        let u1 = ((x + ICON_SIZE) as f32 - 0.5) / ATLAS_W as f32;
        let v1 = ((y + ICON_SIZE) as f32 - 0.5) / ATLAS_H as f32;
        Rect::from_min_max(pos2(u0, v0), pos2(u1, v1))
    }

    /// Returns the UV rect if `icon_id` is resident; otherwise enqueues it in LIFO visible-first order.
    pub fn request_uv(&mut self, icon_id: u32, frame: u64) -> Option<Rect> {
        if self.missing_icons.contains(&icon_id) {
            return None;
        }
        if let Some(&slot) = self.resident.get(&icon_id) {
            let seq = self.next_seq();
            if let Some(entry) = self.slots[usize::from(slot)].as_mut() {
                entry.last_used_frame = frame;
                entry.seq = seq;
            }
            return Some(Self::slot_uv(slot));
        }
        if self.in_flight.contains_key(&icon_id) {
            return None;
        }
        if self.pending_set.contains(&icon_id) {
            if let Some(pos) = self.pending_lifo.iter().position(|&id| id == icon_id) {
                self.pending_lifo.remove(pos);
            }
            self.pending_lifo.push(icon_id);
        } else {
            self.pending_set.insert(icon_id);
            self.pending_lifo.push(icon_id);
        }
        None
    }

    /// Pops up to `max_per_frame` visible-first pending icons and assigns free or LRU-evicted slots.
    pub fn plan_uploads(&mut self, max_per_frame: usize) -> Vec<IconUploadOp> {
        let mut ops = Vec::new();
        while ops.len() < max_per_frame {
            let Some(icon_id) = self.pending_lifo.pop() else {
                break;
            };
            self.pending_set.remove(&icon_id);
            if self.missing_icons.contains(&icon_id)
                || self.resident.contains_key(&icon_id)
                || self.in_flight.contains_key(&icon_id)
            {
                continue;
            }
            let Some(slot) = self.allocate_slot() else {
                self.pending_set.insert(icon_id);
                self.pending_lifo.push(icon_id);
                break;
            };
            self.in_flight.insert(icon_id, slot);
            ops.push(IconUploadOp {
                icon_id,
                dst_px: Self::slot_origin_px(slot),
                slot,
            });
        }
        ops
    }

    /// Commits a completed upload into `slot`, making `icon_id` immediately resident.
    pub fn mark_uploaded(&mut self, icon_id: u32, slot: u16, frame: u64) {
        let slot_idx = usize::from(slot);
        if slot_idx >= CAPACITY {
            return;
        }
        self.in_flight.remove(&icon_id);
        self.remove_pending(icon_id);
        self.missing_icons.remove(&icon_id);

        if let Some(prev) = self.slots[slot_idx]
            && prev.icon_id != icon_id
        {
            self.resident.remove(&prev.icon_id);
        }
        if let Some(old_slot) = self.resident.insert(icon_id, slot)
            && old_slot != slot
        {
            self.slots[usize::from(old_slot)] = None;
        }
        let seq = self.next_seq();
        self.slots[slot_idx] = Some(SlotEntry {
            icon_id,
            last_used_frame: frame,
            seq,
        });
    }

    /// Negatively caches `icon_id` as missing and releases any in-flight or resident slot.
    pub fn mark_missing(&mut self, icon_id: u32) {
        self.in_flight.remove(&icon_id);
        self.remove_pending(icon_id);
        if let Some(slot) = self.resident.remove(&icon_id) {
            self.slots[usize::from(slot)] = None;
        }
        self.missing_icons.insert(icon_id);
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "verified by icon_atlas unit tests and future diagnostics"
        )
    )]
    pub fn is_missing(&self, icon_id: u32) -> bool {
        self.missing_icons.contains(&icon_id)
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "verified by icon_atlas unit tests and future diagnostics"
        )
    )]
    pub fn resident_count(&self) -> usize {
        self.resident.len()
    }

    pub fn pending_count(&self) -> usize {
        self.pending_lifo.len()
    }

    fn next_seq(&mut self) -> u64 {
        self.access_seq = self.access_seq.wrapping_add(1);
        self.access_seq
    }

    fn remove_pending(&mut self, icon_id: u32) {
        if self.pending_set.remove(&icon_id)
            && let Some(pos) = self.pending_lifo.iter().position(|&id| id == icon_id)
        {
            self.pending_lifo.remove(pos);
        }
    }

    fn slot_in_flight(&self, slot: u16) -> bool {
        self.in_flight.values().any(|&reserved| reserved == slot)
    }

    fn allocate_slot(&mut self) -> Option<u16> {
        for (idx, entry) in self.slots.iter().enumerate() {
            let slot = idx as u16;
            if entry.is_none() && !self.slot_in_flight(slot) {
                return Some(slot);
            }
        }
        let mut victim: Option<(u16, u64, u64)> = None;
        for (idx, entry) in self.slots.iter().enumerate() {
            let slot = idx as u16;
            if self.slot_in_flight(slot) {
                continue;
            }
            let Some(meta) = entry else {
                continue;
            };
            let is_older = match victim {
                None => true,
                Some((_, best_frame, best_seq)) => {
                    (meta.last_used_frame, meta.seq) < (best_frame, best_seq)
                }
            };
            if is_older {
                victim = Some((slot, meta.last_used_frame, meta.seq));
            }
        }
        let (slot, _, _) = victim?;
        if let Some(evicted) = self.slots[usize::from(slot)].take() {
            self.resident.remove(&evicted.icon_id);
        }
        Some(slot)
    }
}
