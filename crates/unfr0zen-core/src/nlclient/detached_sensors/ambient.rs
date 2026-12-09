//! Publish the scalar the native ALS handler actually accepts.
//!
//! The diagnostic snapshot's historical channel labels do not identify the
//! ordinary ambient-light payload. Observe the checked first halfword at its
//! native cache store instead; invalid frames and 0xffff never reach this hook.
use super::{
    branch, device, encoded_branch, load, prefix, referencing_instructions, require, unique, Arm, Elf, Result,
};
use serde::Serialize;
use std::collections::BTreeMap;

const FORMAT: &[u8] = b"backplate controller: ambient light %u\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Sites {
    pub handler: u32,
    pub store: u32,
    pub logger: u32,
    original: u32,
}

pub(super) fn discover(elf: &Elf, arm: &Arm, imports: &BTreeMap<String, u32>) -> Result<Sites> {
    let text = prefix(elf, b"backplate controller: got bad length for MSG_ALS (")?
        .ok_or_else(|| crate::Error::Device("ambient light: no native ALS diagnostic".into()))?;
    let handler = unique(super::referencing_functions(elf, arm, text), "ambient light handler")?;
    let code = arm.full_code(handler)?;
    require(code.len() >= 19, "ambient light handler is truncated")?;
    let w: Vec<_> = code.iter().map(|i| i.word).collect();
    // The native frame is eight-byte aligned at the store: push three words,
    // then reserve three. The trampoline preserves this ABI for the logger.
    require(
        w[..5] == [0xe92d_4030, 0xe1a0_4000, 0xe24d_d00c, 0xe1a0_0001, 0xe1a0_5001]
            && w[6..9] == [0xe1d0_30b2, 0xe1a0_0005, 0xe353_0004]
            && w[11..14] == [0xe1d0_30b0, 0xe30f_2fff, 0xe153_0002]
            && load(w[15]) == Some((2, 4, 1056))
            && w[16] == 0xe584_32fc
            && w[17] == 0xe352_0000,
        "unrecognized checked ambient light cache store",
    )?;
    let header = branch(code[5].address, w[5], 0xeb)
        .ok_or_else(|| crate::Error::Device("ambient light: no frame header getter".into()))?;
    let payload = branch(code[10].address, w[10], 0xeb)
        .ok_or_else(|| crate::Error::Device("ambient light: no frame payload getter".into()))?;
    let h = arm.body(header)?;
    let p = arm.body(payload)?;
    require(
        h.len() == 4
            && load(h[0].word) == Some((0, 0, 8))
            && h[1].word == 0xe350_0000
            && h[2].word == 0x1280_0008
            && h[3].word == 0xe12f_ff1e
            && p.len() == 5
            && load(p[0].word) == Some((0, 0, 8))
            && p[1].word == 0xe350_0000
            && p[2].word == 0x012f_ff1e
            && p[3].word == 0xe280_000c
            && branch(p[4].address, p[4].word, 0xea).is_some(),
        "unrecognized ambient light frame getters",
    )?;
    let bad_length = branch(code[9].address, w[9], 0x1a)
        .ok_or_else(|| crate::Error::Device("ambient light: no bad-length rejection".into()))?;
    let invalid = branch(code[14].address, w[14], 0x0a)
        .ok_or_else(|| crate::Error::Device("ambient light: no invalid-reading rejection".into()))?;
    let end = code.last().unwrap().address + 4;
    require(
        bad_length > code[18].address
            && bad_length < end
            && invalid > code[18].address
            && invalid < bad_length
            && branch(code[18].address, w[18], 0x1a).is_some_and(|at| at > code[18].address && at < invalid),
        "ambient light rejections do not bypass the sample store",
    )?;

    let logger = *imports
        .get("nlLogWithComponent")
        .ok_or_else(|| crate::Error::Device("ambient light: no native logger".into()))?;
    let references = referencing_instructions(elf, text);
    let reference = unique(
        code.iter().filter_map(|i| references.contains(&i.address).then_some(i.address)),
        "ambient light bad-length diagnostic reference",
    )?;
    // Independent diagnostic arguments may be scheduled between component
    // zero and the format-address calculation. This exact sequence loads
    // the checked header length and stores the expected length on the stack.
    let component = elf.read(reference - 4)? == 0xe3a0_1000
        || (reference >= bad_length + 16
            && elf.read(reference - 16)? == 0xe3a0_1000
            && elf.read(reference - 12)? == 0xe1d0_30b2
            && elf.read(reference - 8)? == 0xe3a0_0004
            && elf.read(reference - 4)? == 0xe58d_0000);
    require(
        reference >= bad_length && component && branch(reference + 4, elf.read(reference + 4)?, 0xeb) == Some(logger),
        "ambient light diagnostic does not use the expected native logger ABI",
    )?;
    Ok(Sites { handler, store: code[16].address, logger, original: w[16] })
}

/// One fixed-size line per accepted native sample, including an actual zero.
/// No timer, diagnostic request, invented channel, or writable payload state.
pub(super) fn append(address: u32, sites: &Sites) -> Result<(Vec<u8>, (u32, u32))> {
    let code = [
        sites.original,
        0xe92d_500f, // push {r0-r3,r12,lr}: preserve all caller-saved core registers
        0xe3a0_0002, // normal diagnostic level, matching native measurement logs
        0xe3a0_1000, // no component, as in the handler's own diagnostics
        0xe28f_2008, // adr r2, format at address+32 (this instruction's PC+8)
        encoded_branch(address + 20, sites.logger, 0xeb00_0000)?,
        0xe8bd_500f,
        encoded_branch(address + 28, sites.store + 4, 0xea00_0000)?,
    ];
    // The original next instruction is CMP r2,#0, so logger condition flags
    // cannot affect the resumed handler. Its original LR is restored as well.
    let mut bytes: Vec<u8> = code.into_iter().flat_map(u32::to_le_bytes).collect();
    bytes.extend(FORMAT);
    bytes.resize(super::align(bytes.len(), 4)?, 0);
    let redirect = encoded_branch(sites.store, address, 0xea00_0000)?;
    if bytes.len() > 128 {
        return device("ambient light trampoline exceeds its fixed bound");
    }
    Ok((bytes, (sites.store, redirect)))
}
