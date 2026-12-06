use crate::renderer::{
    dxbc_ps_discard_count, dxbc_ps_output_count, dxbc_ps_uses_discard, shaders::compile_hlsl,
};
use crate::tests::shader_disassembly::{assembly_uses_discard, disassemble};
use anyhow::Result;

const RET: u32 = (1 << 24) | 62;

fn program(chunk_tag: &[u8; 4], declared_words: u32, instructions: &[u32]) -> Vec<u8> {
    let chunk_size = 8 + (instructions.len() * 4) as u32;
    let file_size = 44 + chunk_size;
    let mut bytes = Vec::with_capacity(file_size as usize);
    bytes.extend_from_slice(b"DXBC");
    bytes.extend_from_slice(&[0; 16]);
    for word in [1, file_size, 1, 36] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(chunk_tag);
    for &word in [chunk_size, 0x50, declared_words]
        .iter()
        .chain(instructions)
    {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

fn check_fxc(source: &str, expected: bool) -> Result<()> {
    let bytes = compile_hlsl(source, "main", "ps_5_0")?;
    let text = disassemble(&bytes)?;
    assert!(
        text.lines()
            .any(|line| line.trim_start().starts_with("dcl_immediateConstantBuffer")),
        "FXC must emit opcode 53 for this fixture"
    );
    assert_eq!(assembly_uses_discard(&text), expected);
    assert_eq!(dxbc_ps_output_count(&bytes), 1);
    assert_eq!(dxbc_ps_uses_discard(&bytes), expected);
    Ok(())
}

#[test]
fn stage4_fxc_immediate_buffer_containing_thirteen_has_no_discard() -> Result<()> {
    check_fxc(include_str!("dxbc/constant_without_discard.hlsl"), false)
}

#[test]
fn stage4_fxc_discard_after_immediate_buffer_is_detected() -> Result<()> {
    check_fxc(include_str!("dxbc/clip_after_constant.hlsl"), true)
}

#[test]
fn stage4_dcl_output_siv_uses_instruction_length_before_discard() {
    // A token-walk fixture, independent of pixel-stage output-semantic validation.
    let declaration = [(4 << 24) | 103, 0x0010_20f2, 0, 1];
    let discard = [(3 << 24) | (1 << 18) | 13, 0x0010_000a, 0];
    let no_discard = [&declaration[..], &[RET]].concat();
    let with_discard = [&declaration[..], &discard, &[RET]].concat();
    for tag in [b"SHDR", b"SHEX"] {
        assert!(!dxbc_ps_uses_discard(&program(tag, 7, &no_discard)));
        assert!(dxbc_ps_uses_discard(&program(tag, 10, &with_discard)));
    }
}

#[test]
fn stage4_truncated_or_malformed_program_keeps_discard_safe_path() {
    let bad_cases: &[(&str, u32, &[u32])] = &[
        ("missing version and length in declared range", 0, &[]),
        ("declared length is one", 1, &[]),
        ("declared instructions extend beyond chunk", 4, &[RET]),
        ("zero-length normal instruction", 3, &[54]),
        (
            "SIV missing its name token",
            4,
            &[(2 << 24) | 103, 0x0010_20f2],
        ),
        (
            "normal instruction crosses declared end",
            3,
            &[(2 << 24) | 54, 0],
        ),
        ("CUSTOMDATA length word past declared end", 3, &[53, 2]),
        ("CUSTOMDATA length of zero", 4, &[53, 0]),
        ("CUSTOMDATA length of one", 4, &[53, 1]),
        ("CUSTOMDATA crosses declared end", 4, &[53, 3, 0]),
        ("CUSTOMDATA oversized length", 4, &[53, u32::MAX]),
    ];
    let incorrectly_opaque: Vec<_> = bad_cases
        .iter()
        .filter(|(_, declared, words)| !dxbc_ps_uses_discard(&program(b"SHEX", *declared, words)))
        .map(|(label, _, _)| *label)
        .collect();
    assert!(
        incorrectly_opaque.is_empty(),
        "malformed programs classified opaque: {incorrectly_opaque:?}"
    );
}

#[test]
fn stage4_shader_chunk_ends_at_a_dword_and_respects_the_declared_program() {
    let mut partial = program(b"SHDR", 3, &[RET]);
    partial.push(0);
    let size = partial.len() as u32;
    partial[24..28].copy_from_slice(&size.to_le_bytes());
    partial[40..44].copy_from_slice(&13u32.to_le_bytes());
    assert!(dxbc_ps_uses_discard(&partial));

    let mut cut = program(b"SHEX", 3, &[RET]);
    cut.pop();
    assert!(dxbc_ps_uses_discard(&cut));
    let mut short_container = program(b"SHDR", 3, &[RET]);
    let missing_last_byte = short_container.len() as u32 - 1;
    short_container[24..28].copy_from_slice(&missing_last_byte.to_le_bytes());
    assert!(dxbc_ps_uses_discard(&short_container));
    assert!(!dxbc_ps_uses_discard(&program(b"SHEX", 4, &[53, 2])));
    assert!(!dxbc_ps_uses_discard(&program(b"SHDR", 3, &[RET, 13])));
}

#[test]
fn dxbc_discard_count_distinguishes_single_vs_multiple_discards() {
    let dcl_siv = [(4 << 24) | 103, 0x0010_20f2, 0, 1];
    let discard = [(3 << 24) | (1 << 18) | 13, 0x0010_000a, 0];
    let zero = [&dcl_siv[..], &[RET]].concat();
    let one = [&dcl_siv[..], &discard, &[RET]].concat();
    let two = [&dcl_siv[..], &discard, &discard, &[RET]].concat();
    assert_eq!(dxbc_ps_discard_count(&program(b"SHEX", 7, &zero)), Some(0));
    assert_eq!(dxbc_ps_discard_count(&program(b"SHEX", 10, &one)), Some(1));
    assert_eq!(dxbc_ps_discard_count(&program(b"SHEX", 13, &two)), Some(2));
    assert_eq!(dxbc_ps_discard_count(&program(b"SHEX", 0, &[])), None);
}
