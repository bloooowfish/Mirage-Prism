//! Seek-friendly two-window buffered reader for SqPack `.dat` files.
//!
//! `physis::read_texture_file` alternates between a 2-byte block-size table near the file header
//! and 16 KiB data blocks far ahead. A single read window refills twice per block once the data
//! has moved past the window (≈32× read amplification for textures over 256 KiB). This reader
//! keeps a large main window for the streaming data and a small auxiliary window for back-seeks
//! to the table, so both access streams stay resident.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

/// One buffered window of the underlying file.
struct Window {
    buf: Vec<u8>,
    capacity: usize,
    start: u64,
    len: usize,
    /// Access-clock value of the last hit or refill (for LRU victim selection).
    stamp: u64,
}

impl Window {
    /// The buffer is allocated on first refill so readers that never back-seek skip the aux cost.
    const fn new(capacity: usize) -> Self {
        Self {
            buf: Vec::new(),
            capacity,
            start: 0,
            len: 0,
            stamp: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn end(&self) -> u64 {
        self.start.saturating_add(self.len as u64)
    }

    fn contains(&self, pos: u64) -> bool {
        !self.is_empty() && pos >= self.start && pos < self.end()
    }

    /// Copies from the window at absolute `pos`; caller guarantees `contains(pos)`.
    fn copy_out(&self, pos: u64, dst: &mut [u8]) -> usize {
        let off = (pos - self.start) as usize;
        let n = (self.len - off).min(dst.len());
        dst[..n].copy_from_slice(&self.buf[off..off + n]);
        n
    }

    fn refill<F: Read>(&mut self, file: &mut F, pos: u64, stamp: u64) -> io::Result<()> {
        if self.buf.len() < self.capacity {
            self.buf.resize(self.capacity, 0);
        }
        self.len = 0;
        let n = file.read(&mut self.buf)?;
        self.start = pos;
        self.len = n;
        self.stamp = stamp;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Main,
    Aux,
}

/// Buffered `.dat` reader that preserves its windows across `SeekFrom::Start` calls.
pub(crate) struct CachedReader<F = File> {
    file: F,
    main: Window,
    aux: Window,
    pos: u64,
    clock: u64,
}

impl CachedReader<File> {
    pub(crate) fn new(file: File) -> Self {
        Self::with_capacities(file, Self::MAIN_CAPACITY, Self::AUX_CAPACITY)
    }
}

impl<F: Read + Seek> CachedReader<F> {
    /// Streaming data window (also the direct-read threshold).
    pub(crate) const MAIN_CAPACITY: usize = 256 * 1024;
    /// Back-seek window: a texture block-size table is a few KiB (2 bytes per 16 KiB block).
    pub(crate) const AUX_CAPACITY: usize = 32 * 1024;

    pub(crate) fn with_capacities(file: F, main_capacity: usize, aux_capacity: usize) -> Self {
        Self {
            file,
            main: Window::new(main_capacity.max(1)),
            aux: Window::new(aux_capacity.max(1)),
            pos: 0,
            clock: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn get_ref(&self) -> &F {
        &self.file
    }

    fn window_mut(&mut self, slot: Slot) -> &mut Window {
        match slot {
            Slot::Main => &mut self.main,
            Slot::Aux => &mut self.aux,
        }
    }

    /// Picks the window to refill for a miss at `pos`.
    ///
    /// Streaming data always goes to the large main window: a miss that continues just past
    /// either window's end refills main. Other misses (back-seeks, jumps to another file) fill an
    /// empty window first, then replace the least-recently-used one, so a texture's block-size
    /// table settles in the aux window while its data streams through main.
    fn refill_target(&self, pos: u64) -> Slot {
        if self.main.is_empty() {
            return Slot::Main;
        }
        let reach = self.main.capacity as u64;
        let continues = |w: &Window| !w.is_empty() && pos >= w.end() && pos - w.end() < reach;
        if continues(&self.main) || continues(&self.aux) {
            return Slot::Main;
        }
        if self.aux.is_empty() {
            return Slot::Aux;
        }
        if self.main.stamp <= self.aux.stamp {
            Slot::Main
        } else {
            Slot::Aux
        }
    }
}

impl<F: Read + Seek> Read for CachedReader<F> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }
        self.clock = self.clock.wrapping_add(1);
        let pos = self.pos;
        let hit = if self.main.contains(pos) {
            Some(Slot::Main)
        } else if self.aux.contains(pos) {
            Some(Slot::Aux)
        } else {
            None
        };
        if let Some(slot) = hit {
            let clock = self.clock;
            let window = self.window_mut(slot);
            window.stamp = clock;
            let n = window.copy_out(pos, dst);
            self.pos += n as u64;
            return Ok(n);
        }

        self.file.seek(SeekFrom::Start(pos))?;
        if dst.len() >= self.main.capacity {
            let n = self.file.read(dst)?;
            self.pos += n as u64;
            return Ok(n);
        }
        let slot = self.refill_target(pos);
        let clock = self.clock;
        let Self {
            file, main, aux, ..
        } = self;
        let window = match slot {
            Slot::Main => main,
            Slot::Aux => aux,
        };
        window.refill(file, pos, clock)?;
        if window.is_empty() {
            return Ok(0);
        }
        let n = window.copy_out(pos, dst);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<F: Read + Seek> Seek for CachedReader<F> {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(p) => p,
            SeekFrom::Current(delta) => self
                .pos
                .checked_add_signed(delta)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before 0"))?,
            SeekFrom::End(delta) => {
                let end = self.file.seek(SeekFrom::End(0))?;
                end.checked_add_signed(delta)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before 0"))?
            }
        };
        self.pos = next;
        Ok(next)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.pos)
    }
}
