//! Complete the MCU's read-only startup acknowledgement while detached.
//!
//! The MCU emits thirteen logical switch readbacks before measurement
//! reporting starts. Acknowledging their actual bit-zero values permits the
//! next normal reporter tick to start sampling. This path never invokes the
//! native wiring handler, changes outputs, or invents an expected pin state.
use super::{branch, calls, device, encoded_branch, load, named_function, prefix, require, unique, Arm, Elf, Result};
use serde::Serialize;
use std::collections::BTreeMap;

const ACK: &[u8] = b"backplate controller: sending wire ACK\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Sites {
    pub reply: u16,
    pub acknowledge: u32,
    header: u32,
    payload: u32,
    tick: u32,
}

pub(super) fn discover(elf: &Elf, arm: &Arm, mapper: u32, imports: &BTreeMap<String, u32>, tick: u32) -> Result<Sites> {
    let acknowledge = named_function(elf, arm, ACK, "read-only wire acknowledgement")?;
    let send = named_function(elf, arm, super::SEND_UNINITIALIZED, "backplate startup SendMessage")?;
    let code = arm.body(acknowledge)?;
    let sends: Vec<_> =
        code.iter().enumerate().filter(|(_, i)| branch(i.address, i.word, 0xeb) == Some(send)).collect();
    let [(index, _)] = sends[..] else { return device("detached startup: ambiguous acknowledgement sender") };
    require(
        code[..index].iter().any(|i| i.word == 0xe3a0_108f) && code[..index].iter().any(|i| i.word == 0xe3a0_3016),
        "startup acknowledgement is not the native thirteen-byte check",
    )?;
    let text = super::super::discovery::string_address(elf, ACK)
        .ok_or_else(|| crate::Error::Device("missing startup acknowledgement diagnostic".into()))?;
    let references = super::super::discovery::referencing_instructions(elf, text);
    let reference = unique(
        code.iter().filter_map(|i| references.contains(&i.address).then_some(i.address)),
        "wire acknowledgement diagnostic reference",
    )?;
    let logger = code
        .iter()
        .filter(|i| i.address > reference)
        .find_map(|i| branch(i.address, i.word, 0xeb))
        .ok_or_else(|| crate::Error::Device("missing wire acknowledgement logger".into()))?;
    require(
        calls(arm, acknowledge)?.iter().all(|&target| {
            target == send || target == logger || Some(target) == imports.get("__stack_chk_fail").copied()
        }),
        "wire acknowledgement contains another operation",
    )?;

    let text = prefix(elf, b"backplate controller: got bad length for MSG_WIRES (")?
        .ok_or_else(|| crate::Error::Device("missing native logical switch readback diagnostic".into()))?;
    let handler = unique(super::referencing_functions(elf, arm, text), "native logical switch readback handler")?;
    let handlers = BTreeMap::from([("MSG_WIRES".to_owned(), handler)]);
    let dispatch = super::dispatcher(elf, arm, &handlers)?;
    let events = super::events(elf, arm, dispatch, &handlers)?;
    let types = super::wire_types(elf, arm, mapper, &events)?;
    let reply = types["MSG_WIRES"];
    require(reply <= 255, "logical switch readback type does not fit the receive gate")?;

    let mut getters = Vec::new();
    for window in arm.full_code(handler)?.windows(6) {
        let Some(header) = branch(window[0].address, window[0].word, 0xeb) else { continue };
        let Some(payload) = branch(window[5].address, window[5].word, 0xeb) else { continue };
        if window[1].word == 0xe1d0_30b2
            && window[2].word & 0xffff_fff0 == 0xe1a0_0000
            && window[3].word == 0xe353_000d
            && branch(window[4].address, window[4].word, 0x1a).is_some()
        {
            let h = arm.body(header)?;
            let p = arm.body(payload)?;
            if h.len() == 4
                && load(h[0].word) == Some((0, 0, 8))
                && h[1].word == 0xe350_0000
                && h[2].word == 0x1280_0008
                && h[3].word == 0xe12f_ff1e
                && p.len() == 5
                && load(p[0].word) == Some((0, 0, 8))
                && p[1].word == 0xe350_0000
                && p[2].word == 0x012f_ff1e
                && p[3].word == 0xe280_000c
                && branch(p[4].address, p[4].word, 0xea).is_some()
            {
                getters.push((header, payload));
            }
        }
    }
    let (header, payload) = unique(getters, "thirteen-byte logical readback getters")?;
    Ok(Sites { reply, acknowledge, header, payload, tick })
}

/// C ABI: (native controller, its native frame event). The thirteen-byte
/// temporary buffer is aligned, bounded, and contains only actual bit states.
pub(super) fn append(address: u32, sites: &Sites) -> Result<Vec<u8>> {
    let mut code = vec![0xe92d_4070, 0xe24d_d010, 0xe1a0_4000, 0xe1a0_5001, 0xe1a0_0001];
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.header, 0xeb00_0000)?);
    code.push(0xe350_0000);
    let no_header = code.len();
    code.push(0);
    code.extend([0xe1d0_30b2, 0xe353_000d]);
    let bad_length = code.len();
    code.push(0);
    code.push(0xe1a0_0005);
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.payload, 0xeb00_0000)?);
    code.push(0xe350_0000);
    let no_payload = code.len();
    code.push(0);
    code.push(0xe3a0_2000);
    let copy = address + 4 * code.len() as u32;
    code.extend([
        0xe7d0_3002, // read actual logical switch byte, including optional fault flags
        0xe203_3001, // CHECK_SWITCHES compares only bit zero
        0xe7cd_3002,
        0xe282_2001,
        0xe352_000d,
    ]);
    code.push(encoded_branch(address + 4 * code.len() as u32, copy, 0x1a00_0000)?);
    code.extend([0xe1a0_0004, 0xe1a0_100d]);
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.acknowledge, 0xeb00_0000)?);
    code.push(0xe350_0000);
    let failed = code.len();
    code.push(0);
    code.push(0xe1a0_0004);
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.tick, 0xeb00_0000)?);
    let done = address + 4 * code.len() as u32;
    for index in [no_header, bad_length, no_payload, failed] {
        code[index] = encoded_branch(
            address + 4 * index as u32,
            done,
            if index == bad_length || index == failed { 0x1a00_0000 } else { 0x0a00_0000 },
        )?;
    }
    code.extend([0xe28d_d010, 0xe8bd_8070]);
    Ok(code.into_iter().flat_map(u32::to_le_bytes).collect())
}
