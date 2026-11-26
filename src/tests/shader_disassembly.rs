use anyhow::Result;
use windows::Win32::Graphics::Direct3D::Fxc::D3DDisassemble;

pub(super) fn disassemble(bytecode: &[u8]) -> Result<String> {
    // SAFETY: D3DDisassemble borrows these bytes for the call and returns an owning blob.
    let blob = unsafe { D3DDisassemble(bytecode.as_ptr().cast(), bytecode.len(), 0, None)? };
    // SAFETY: The blob owns this disassembly byte range until after the text has been copied.
    let text = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    Ok(std::str::from_utf8(text)?.to_owned())
}

pub(super) fn assembly_uses_discard(text: &str) -> bool {
    text.lines().any(|line| {
        matches!(
            line.split_ascii_whitespace().next(),
            Some("discard" | "discard_z" | "discard_nz")
        )
    })
}
