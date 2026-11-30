pub mod pap;
pub mod plt;
pub mod sklb;
pub mod spline;
pub mod tagfile;

use anyhow::{Result, bail};

/// Bounds-checked little-endian byte reader shared by Havok/animation parsers.
#[derive(Clone, Debug)]
pub struct ByteCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteCursor<'a> {
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    #[must_use]
    pub fn pos(&self) -> usize {
        self.pos
    }

    #[must_use]
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        let Some(&b) = self.data.get(self.pos) else {
            bail!("unexpected EOF reading u8 at offset {}", self.pos);
        };
        self.pos += 1;
        Ok(b)
    }

    pub fn read_u32_le(&mut self) -> Result<u32> {
        let bytes = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn read_f32_le(&mut self) -> Result<f32> {
        let bytes = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| anyhow::anyhow!("offset overflow reading {len} bytes"))?;
        let Some(slice) = self.data.get(self.pos..end) else {
            bail!(
                "unexpected EOF reading {} bytes at offset {} (len={})",
                len,
                self.pos,
                self.data.len()
            );
        };
        self.pos = end;
        Ok(slice)
    }
}
