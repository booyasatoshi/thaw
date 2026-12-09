//! Optional display telemetry for the native Home Assistant cards.
//!
//! Only a fully identified UiDisplayChange reporter is wrapped. Builds with
//! no matching telemetry retain their original display path unchanged.

use super::arm::Arm;
use super::discovery::{imported, referencing_functions, require, string_address, unique};
use super::elf::{word, Elf};
use crate::{device, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UiChange {
    pub reporter: u32,
    pub calls: Vec<u32>,
}

/// Find the reporter from its event name and the two arguments it passes to
/// nlLogEvent. Scans code in place rather than retaining the branch graph.
pub(super) fn discover(elf: &Elf, arm: &Arm) -> Result<UiChange> {
    let imports = imported(elf)?;
    let Some(&logger) = imports.get("nlLogEvent") else { return device("missing nlLogEvent") };
    let name = string_address(elf, b"UiDisplayChange\0")
        .ok_or_else(|| crate::Error::Device("missing unique UiDisplayChange event name".into()))?;
    let mut reporters = Vec::new();
    for start in referencing_functions(elf, arm, name) {
        let code = arm.code(start, Some(0x80))?;
        let stores = |register: &str, offset: i32| {
            code.iter().any(|ins| {
                ins.name == "str"
                    && ins.ops.first().and_then(|op| op.reg()) == Some(register)
                    && ins
                        .ops
                        .get(1)
                        .and_then(|op| op.mem())
                        .is_some_and(|(base, disp, _)| base == "sp" && disp == offset)
            })
        };
        if code
            .iter()
            .find(|ins| ins.name == "bl")
            .is_some_and(|ins| ins.ops.first().and_then(|op| op.imm()) == Some(logger))
            && stores("r0", 0)
            && stores("r1", 4)
        {
            reporters.push(start);
        }
    }
    let reporter = unique(reporters, "UiDisplayChange reporter")?;
    let mut calls = Vec::new();
    for section in elf.sections.iter().filter(|section| section.kind == 1 && section.flags & 4 != 0) {
        for offset in (section.offset..section.offset + section.size).step_by(4) {
            let instruction = word(elf.data, offset)?;
            if instruction & 0x0e00_0000 != 0x0a00_0000 || instruction >> 28 == 0xf {
                continue;
            }
            let address = section.address + (offset - section.offset) as u32;
            let delta = (((instruction & 0xff_ffff) << 8) as i32) >> 6;
            if address.wrapping_add(8).wrapping_add(delta as u32) == reporter {
                require(instruction >> 28 == 0xe, "conditional UiDisplayChange branch")?;
                calls.push(address);
            }
        }
    }
    require(!calls.is_empty(), "no UiDisplayChange callers")?;
    Ok(UiChange { reporter, calls })
}

/// Redirect each unconditional call or tail call without changing its kind.
pub(super) fn redirect(source: &[u8], output: &mut [u8], elf: &Elf, report: &UiChange, target: u32) -> Result<()> {
    for &address in &report.calls {
        let at = elf.offset(address)?;
        let instruction = word(source, at)?;
        let delta = target as i64 - address as i64 - 8;
        require(
            matches!(instruction >> 24, 0xea | 0xeb) && delta % 4 == 0 && (-(1 << 25)..(1 << 25)).contains(&delta),
            "invalid UiDisplayChange redirect",
        )?;
        let replacement = (instruction & 0xff00_0000) | (((delta >> 2) as u32) & 0xff_ffff);
        output[at..at + 4].copy_from_slice(&replacement.to_le_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nlclient::elf::Section;

    fn elf(data: &[u8]) -> Elf<'_> {
        Elf {
            data,
            sections: vec![Section {
                name: ".text".into(),
                kind: 1,
                flags: 6,
                address: 0x1000,
                offset: 0,
                size: data.len(),
                link: 0,
                info: 0,
                align: 4,
            }],
        }
    }

    #[test]
    fn redirected_calls_keep_their_link_bit() {
        let source: Vec<_> = [0xeb00_003eu32, 0xea00_003d].into_iter().flat_map(u32::to_le_bytes).collect();
        let mut output = source.clone();
        let report = UiChange { reporter: 0x1100, calls: vec![0x1000, 0x1004] };
        redirect(&source, &mut output, &elf(&source), &report, 0x1200).unwrap();
        assert_eq!(word(&output, 0).unwrap(), 0xeb00_007e);
        assert_eq!(word(&output, 4).unwrap(), 0xea00_007d);
    }

    #[test]
    fn unsupported_branches_and_out_of_range_hooks_are_refused() {
        let source = 0x1b00_003eu32.to_le_bytes();
        let report = UiChange { reporter: 0x1100, calls: vec![0x1000] };
        assert!(redirect(&source, &mut source.to_vec(), &elf(&source), &report, 0x1200).is_err());
        let source = 0xeb00_003eu32.to_le_bytes();
        assert!(redirect(&source, &mut source.to_vec(), &elf(&source), &report, 0x8000_0000).is_err());
        assert!(redirect(&source, &mut source.to_vec(), &elf(&source), &report, 0x1201).is_err());
    }
}
