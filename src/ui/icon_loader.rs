use crate::assets::tex::{DecodedRgba8, decode_tex_mip0_premul_rgba8};
use crate::assets::{FastSqPack, SqPackReaderPool};

pub fn icon_hr1_path(icon_id: u32) -> String {
    let group = (icon_id / 1000) * 1000;
    format!("ui/icon/{group:06}/{icon_id:06}_hr1.tex")
}

pub fn icon_sd_path(icon_id: u32) -> String {
    let group = (icon_id / 1000) * 1000;
    format!("ui/icon/{group:06}/{icon_id:06}.tex")
}

/// Decodes a game UI icon (`_hr1.tex` preferred, SD `.tex` fallback) into premultiplied RGBA8.
pub fn decode_icon_rgba8(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    icon_id: u32,
) -> Option<DecodedRgba8> {
    if icon_id == 0 {
        return None;
    }
    let hr1 = icon_hr1_path(icon_id);
    if let Ok(bytes) = fast.read_with_pool(&hr1, pool)
        && let Ok(decoded) = decode_tex_mip0_premul_rgba8(&bytes)
    {
        return Some(decoded);
    }
    let sd = icon_sd_path(icon_id);
    let bytes = fast.read_with_pool(&sd, pool).ok()?;
    decode_tex_mip0_premul_rgba8(&bytes).ok()
}

pub(crate) struct DecodedIconCell {
    pub(crate) op: crate::ui::icon_atlas::IconUploadOp,
    pub(crate) premul_rgba: Option<Vec<u8>>,
}

#[derive(Default)]
struct DecoderShared {
    pending: std::collections::VecDeque<crate::ui::icon_atlas::IconUploadOp>,
    done: std::collections::VecDeque<DecodedIconCell>,
    in_flight: usize,
    shutting_down: bool,
}

pub(crate) struct AsyncIconDecoder {
    shared: std::sync::Arc<(std::sync::Mutex<DecoderShared>, std::sync::Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AsyncIconDecoder {
    pub(crate) fn new(fast: std::sync::Arc<crate::assets::FastSqPack>) -> Self {
        let shared = std::sync::Arc::new((
            std::sync::Mutex::new(DecoderShared::default()),
            std::sync::Condvar::new(),
        ));
        let worker_shared = std::sync::Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("mirage-icon-decoder".to_owned())
            .spawn(move || icon_decoder_loop(worker_shared, fast))
            .ok();
        Self { shared, thread }
    }

    pub(crate) fn submit(&self, ops: &[crate::ui::icon_atlas::IconUploadOp]) {
        if ops.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.shared.0.lock() {
            guard.pending.extend(ops.iter().copied());
            self.shared.1.notify_one();
        }
    }

    pub(crate) fn pop_ready(&self) -> Option<DecodedIconCell> {
        self.shared.0.lock().ok()?.done.pop_front()
    }

    pub(crate) fn has_work(&self) -> bool {
        let Ok(guard) = self.shared.0.lock() else {
            return false;
        };
        !guard.done.is_empty() || !guard.pending.is_empty() || guard.in_flight > 0
    }

    pub(crate) fn in_flight_count(&self) -> usize {
        let Ok(guard) = self.shared.0.lock() else {
            return 0;
        };
        guard.done.len() + guard.pending.len() + guard.in_flight
    }
}

impl Drop for AsyncIconDecoder {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.shared.0.lock() {
            guard.shutting_down = true;
            guard.pending.clear();
            self.shared.1.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn icon_decoder_loop(
    shared: std::sync::Arc<(std::sync::Mutex<DecoderShared>, std::sync::Condvar)>,
    fast: std::sync::Arc<crate::assets::FastSqPack>,
) {
    let mut pool = crate::assets::SqPackReaderPool::default();
    let (lock, cv) = &*shared;
    loop {
        let op = {
            let Ok(mut guard) = lock.lock() else {
                break;
            };
            while guard.pending.is_empty() && !guard.shutting_down {
                guard = match cv.wait(guard) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if guard.shutting_down {
                break;
            }
            let Some(op) = guard.pending.pop_front() else {
                continue;
            };
            guard.in_flight += 1;
            op
        };

        let premul_rgba = decode_icon_rgba8(&fast, &mut pool, op.icon_id).map(|decoded| {
            let size = crate::ui::icon_atlas::ICON_SIZE;
            if decoded.width == size && decoded.height == size {
                decoded.premul_rgba
            } else {
                crate::assets::tex::downscale_box_premul(&decoded, size, size).premul_rgba
            }
        });

        if let Ok(mut guard) = lock.lock() {
            guard.in_flight = guard.in_flight.saturating_sub(1);
            if !guard.shutting_down {
                guard.done.push_back(DecodedIconCell { op, premul_rgba });
            }
        }
    }
}
