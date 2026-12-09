//! Keep receiving physical measurements when the display leaves its base.
//!
//! Valid sensor frames can use their normal handlers while detached; the
//! ordinary attached dispatch and control queue remain in place. The native
//! reporter cadence and sensor-only sleep settings keep those measurements
//! running without changing physical attachment or HVAC safety handling.
use super::arm::{Arm, Value};
use super::discovery::{imported, occurrences, referencing_functions, referencing_instructions, unique};
use super::elf::{align, bytes, half, word, Elf};
use crate::{device, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
mod ambient;
mod sleep;
mod startup;

const READ_ERROR: &[u8] = b"nlBackplateController :: HandleRead nlError_Corrupt\0";
const RUN_EXIT: &[u8] = b"backplate: exiting Run()\0";
const QUIET_READ: &[u8] = b"backplate controller: exiting quiet mode, Read\0";
const SEND_UNINITIALIZED: &[u8] =
    b"backplate controller: SendMessage called with uninitialized serial fd, probably simulating\0";
// Message names are checked against the handler's own length diagnostic,
// then traced back through the event dispatcher and the wire-type mapper.
// Buffer terminators and arbitrary MCU diagnostic text are not measurements.
const MEASUREMENTS: &[&str] = &[
    "MSG_TEMP",
    "MSG_PIR",
    "MSG_NEAR_PIR",
    "MSG_PROX",
    "MSG_ALS",
    "MSG_SENSOR",
    "MSG_TP",
    "MSG_TP_WAKE_X",
    "MSG_TEMP_BUF",
    "MSG_TEMP2",
    "MSG_TEMP3",
    "MSG_NEAR_PIR_BUF",
    "MSG_TP_BUF",
    "MSG_PIR_BUF",
    "MSG_PROX_BUF",
    "MSG_ALS_BUF",
    "MSG_PIR_DATA_2",
];

/// Evidence for the one receive gate and the wire types it can admit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sites {
    pub gate: u32,
    pub attached: u32,
    pub reject: u32,
    pub messages: BTreeMap<String, u16>,
    pub queue_gate: u32,
    pub dispatch: u32,
    pub keepalive: Keepalive,
    sleep: sleep::Sites,
    startup: startup::Sites,
    ambient: ambient::Sites,
    object: u32,
    scratch: u32,
    frame: u32,
    wire_type: u32,
    original: u32,
    attached_field: u32,
    queue: u32,
    queue_indirect: bool,
}

/// Detached operation sends only the MCU reporter's empty keepalive frame.
/// The native attached tail still owns every queued control operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Keepalive {
    pub gates: [u32; 2],
    pub tick: u32,
    attached: u32,
    poll: u32,
    object: u32,
    controller: u32,
    last_tx: u32,
    period: u32,
    clock: u32,
    quiet: u32,
}

fn require(ok: bool, message: impl std::fmt::Display) -> Result<()> {
    if ok {
        Ok(())
    } else {
        device(format!("detached sensors: {message}"))
    }
}

fn immediate(w: u32) -> u32 {
    (w & 255).rotate_right(((w >> 8) & 15) * 2)
}

fn destination(at: u32, w: u32) -> u32 {
    at.wrapping_add(8).wrapping_add((((w & 0xff_ffff) << 8) as i32 >> 6) as u32)
}

fn branch(at: u32, w: u32, opcode: u32) -> Option<u32> {
    (w >> 24 == opcode).then_some(destination(at, w))
}

/// An unconditional, positive immediate word load: destination, base, offset.
fn load(w: u32) -> Option<(u32, u32, u32)> {
    (w & 0xfff0_0000 == 0xe590_0000).then_some(((w >> 12) & 15, (w >> 16) & 15, w & 4095))
}

fn calls(arm: &Arm, address: u32) -> Result<Vec<u32>> {
    Ok(arm.body(address)?.iter().filter_map(|i| branch(i.address, i.word, 0xeb)).collect())
}

/// The one complete diagnostic starting with a prefix, when this build has it.
fn prefix(elf: &Elf, text: &[u8]) -> Result<Option<u32>> {
    let mut found = Vec::new();
    for section in elf.sections.iter().filter(|s| s.kind == 1 && s.flags & 2 != 0 && s.flags & 5 == 0) {
        let data = elf.contents(section);
        for at in occurrences(data, text) {
            if (at == 0 || data[at - 1] == 0) && data[at..].contains(&0) {
                found.push(section.address + at as u32);
            }
        }
    }
    if found.is_empty() {
        Ok(None)
    } else {
        unique(found, "detached sensor diagnostic").map(Some)
    }
}

fn handlers(elf: &Elf, arm: &Arm) -> Result<BTreeMap<String, u32>> {
    let mut found = BTreeMap::new();
    for &name in MEASUREMENTS {
        let diagnostic = format!("backplate controller: got bad length for {name} (");
        let Some(text) = prefix(elf, diagnostic.as_bytes())? else { continue };
        let handler = unique(referencing_functions(elf, arm, text), &format!("{name} measurement handler"))?;
        found.insert(name.to_owned(), handler);
    }
    require(
        ["MSG_PIR", "MSG_NEAR_PIR", "MSG_PROX", "MSG_TP"].iter().any(|name| found.contains_key(*name)),
        "no identified physical presence handler",
    )?;
    Ok(found)
}

/// The common event dispatcher calling all of the identified measurement handlers.
fn dispatcher(elf: &Elf, arm: &Arm, handlers: &BTreeMap<String, u32>) -> Result<u32> {
    let targets: BTreeSet<_> = handlers.values().copied().collect();
    let mut callers: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for section in elf.sections.iter().filter(|s| s.kind == 1 && s.flags & 4 != 0) {
        for offset in (section.offset..section.offset + section.size.saturating_sub(3)).step_by(4) {
            let address = section.address + (offset - section.offset) as u32;
            let Some(target) = branch(address, word(elf.data, offset)?, 0xeb) else { continue };
            if targets.contains(&target) {
                if let Some(start) = arm.enclosing(address) {
                    callers.entry(start).or_default().insert(target);
                }
            }
        }
    }
    unique(
        callers.into_iter().filter_map(|(start, calls)| (calls == targets).then_some(start)),
        "measurement event dispatcher",
    )
}

/// Both argument moves must retain their incoming values. Compilers may
/// schedule r1 before r0, but the second move cannot read the first one's
/// overwritten destination instead of its original value.
fn handler_arguments(first: u32, second: u32) -> bool {
    let forward = first & 0xffff_fff0 == 0xe1a0_0000 && second & 0xffff_fff0 == 0xe1a0_1000 && second & 15 != 0;
    let reverse = first & 0xffff_fff0 == 0xe1a0_1000 && second & 0xffff_fff0 == 0xe1a0_0000 && second & 15 != 1;
    forward || reverse
}

/// Resolve the event numbers from the dispatcher's bounded ARM branch table.
fn events(elf: &Elf, arm: &Arm, start: u32, handlers: &BTreeMap<String, u32>) -> Result<BTreeMap<String, u32>> {
    let code = arm.full_code(start)?;
    let end = code.last().ok_or_else(|| crate::Error::Device("empty measurement dispatcher".into()))?.address + 4;
    let mut tables = Vec::new();
    let mut objections = Vec::new();
    for window in code.windows(3) {
        let [subtract, compare, jump] = window else { unreachable!() };
        let register = (subtract.word >> 12) & 15;
        if subtract.word & 0xffff_f000 != 0xe240_0000 | register << 12
            || compare.word & 0xffff_f000 != 0xe350_0000 | register << 16
            || jump.word != 0x908f_f100 | register
            || compare.address != subtract.address + 4
            || jump.address != compare.address + 4
        {
            continue;
        }
        let count = immediate(compare.word) + 1;
        let first = immediate(subtract.word);
        if !(1..=256).contains(&count) || !(1..=255).contains(&first) || first + count > 256 {
            continue;
        }
        let table = jump.address + 8;
        let mut mapped: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut invalid_cases = Vec::new();
        let mut valid = branch(jump.address + 4, elf.read(jump.address + 4)?, 0xea).is_some();
        for index in 0..count {
            let event = first + index;
            let at = table + 4 * index;
            let Some(case) = branch(at, elf.read(at)?, 0xea).filter(|&case| (start..end).contains(&case)) else {
                valid = false;
                break;
            };
            // A handled case passes this controller and the frame to its
            // handler, then keeps that handler's result for the common exit.
            let Some(handler) = branch(case + 8, elf.read(case + 8)?, 0xeb) else { continue };
            if handlers.values().any(|&target| target == handler) {
                let first = elf.read(case)?;
                let second = elf.read(case + 4)?;
                let safe = handler_arguments(first, second) && elf.read(case + 12)? & 0xffff_0fff == 0xe1a0_0000;
                if !safe {
                    invalid_cases.push(format!("{event}@{case:#x}"));
                }
                valid &= safe;
                mapped.entry(handler).or_default().push(event);
            }
        }
        let missing: Vec<_> = handlers
            .iter()
            .filter(|(_, handler)| !mapped.get(handler).is_some_and(|v| v.len() == 1))
            .map(|(name, _)| name.as_str())
            .collect();
        objections.push(format!("{table:#x}: valid={valid}, invalid={invalid_cases:?}, missing={missing:?}"));
        if valid && missing.is_empty() {
            tables.push(handlers.iter().map(|(name, handler)| (name.clone(), mapped[handler][0])).collect());
        }
    }
    require(!tables.is_empty(), format!("no verified measurement event table ({})", objections.join("; ")))?;
    unique(tables, "measurement event numbers")
}

/// The wire-type mapper is a bounded byte-table lookup, returning zero outside it.
fn wire_types(elf: &Elf, arm: &Arm, mapper: u32, events: &BTreeMap<String, u32>) -> Result<BTreeMap<String, u16>> {
    let code = arm.body(mapper)?;
    require(code.len() == 10, "unexpected wire-type mapper length")?;
    let w: Vec<_> = code.iter().map(|i| i.word).collect();
    let register = (w[4] >> 12) & 15;
    require(
        w[0] == 0xe240_0001
            && w[1] == 0xe6ff_0070
            && w[2] & 0xffff_f000 == 0xe350_0000
            && branch(code[3].address, w[3], 0x8a) == Some(code[8].address)
            && load(w[4]).is_some_and(|(rd, base, _)| rd == register && base == 15)
            && w[5] == 0xe08f_0000 | register << 12 | register
            && w[6] == 0xe7d0_0000 | register << 16
            && w[7] == 0xe12f_ff1e
            && w[8] == 0xe3a0_0000
            && w[9] == 0xe12f_ff1e,
        "unexpected bounded wire-type mapper",
    )?;
    let count = immediate(w[2]) + 1;
    require((1..=256).contains(&count), "invalid wire-type table bound")?;
    let literal = code[4].address + 8 + (w[4] & 4095);
    let table = elf.read(literal)?.wrapping_add(code[5].address + 8);
    let section = elf.at(table).ok_or_else(|| crate::Error::Device("missing wire-type table".into()))?;
    require(section.flags & 7 == 2, "wire-type table is not read-only data")?;
    let table = bytes(elf.contents(section), (table - section.address) as usize, count as usize)?;
    let mut messages = BTreeMap::new();
    for (name, &event) in events {
        let raw = unique(
            table.iter().enumerate().filter_map(|(index, &value)| (u32::from(value) == event).then_some(index + 1)),
            &format!("{name} wire message number"),
        )?;
        messages.insert(name.clone(), raw as u16);
    }
    Ok(messages)
}

/// The native event owns one reference to the raw frame. Its deleting
/// destructor releases that reference and the event's twelve-byte allocation.
fn event_ownership(elf: &Elf, arm: &Arm, start: u32, imports: &BTreeMap<String, u32>) -> Result<()> {
    let allocator = imports.get("_Znwj").copied();
    let release = imports.get("_ZNK10nlRefCount7ReleaseEv").copied();
    let add_ref = imports.get("_ZNK10nlRefCount6AddRefEv").copied();
    let delete = imports.get("_ZdlPvj").copied();
    require(
        allocator.is_some() && release.is_some() && add_ref.is_some() && delete.is_some(),
        "missing native event ownership imports",
    )?;
    require(
        elf.read(start + 24)? == 0xe3a0_000c && branch(start + 28, elf.read(start + 28)?, 0xeb) == allocator,
        "unidentified native event allocation",
    )?;
    let constructor = branch(start + 40, elf.read(start + 40)?, 0xeb)
        .ok_or_else(|| crate::Error::Device("missing native sensor event constructor".into()))?;
    let stores = arm.stores(constructor, None)?.0;
    let Some(Value::Number(vtable)) = stores.get(&0).copied() else {
        return device("detached sensors: unidentified native event vtable");
    };
    require(stores.get(&8) == Some(&Value::Number(0)), "unidentified native event frame field")?;
    let destructor = elf.read(vtable + 4)?;
    let destructor_calls = calls(arm, destructor)?;
    let ordinary = destructor_calls.len() == 2
        && Some(destructor_calls[1]) == delete
        && arm.body(destructor)?.iter().any(|i| i.word == 0xe3a0_100c)
        && calls(arm, destructor_calls[0])?.iter().any(|&target| Some(target) == release);
    let inlined = inlined_destructor(elf, arm, vtable, destructor, release.unwrap(), delete.unwrap())?;
    require(ordinary || inlined, "unidentified native event deleting destructor")?;
    let attach = branch(start + 52, elf.read(start + 52)?, 0xeb)
        .ok_or_else(|| crate::Error::Device("missing native event frame setter".into()))?;
    let code = arm.body(attach)?;
    require(
        code.len() == 5
            && code[0].word == 0xe351_0000
            && code[1].word == 0xe580_1008
            && code[2].word == 0x012f_ff1e
            && code[3].word == 0xe1a0_0001
            && branch(code[4].address, code[4].word, 0xea) == add_ref,
        "native event does not retain its raw frame",
    )
}

/// A deleting destructor may inline its nondeleting counterpart. Its
/// native prefix still releases the frame at +8, clears that reference,
/// and calls the same base destructor before freeing twelve bytes.
fn inlined_destructor(elf: &Elf, arm: &Arm, vtable: u32, deleting: u32, release: u32, delete: u32) -> Result<bool> {
    let plain = elf.read(vtable)?;
    let body = arm.body(deleting)?;
    let other = arm.body(plain)?;
    if body.len() != 19 || other.len() != 16 {
        return Ok(false);
    }
    let w: Vec<_> = body.iter().map(|i| i.word).collect();
    let shared = (0..15).filter(|i| !matches!(i, 2 | 9 | 13)).all(|i| w[i] == other[i].word);
    let vtable_load = |start: u32, instruction: u32| -> Result<Option<u32>> {
        if load(instruction).is_none_or(|(rd, base, _)| rd != 3 || base != 15) {
            return Ok(None);
        }
        let literal = start + 16 + (instruction & 4095);
        Ok(Some(elf.read(literal)?.wrapping_add(start + 24).wrapping_add(immediate(w[5]))))
    };
    Ok(shared
        && w[0] == 0xe92d_4010
        && w[1] == 0xe1a0_4000
        && vtable_load(deleting, w[2])? == Some(vtable)
        && vtable_load(plain, other[2].word)? == Some(vtable)
        && w[3] == 0xe590_0008
        && w[4] == 0xe08f_3003
        && w[5] & 0xffff_f000 == 0xe283_3000
        && w[6] == 0xe350_0000
        && w[7] == 0xe584_3000
        && branch(deleting + 32, w[8], 0x0a) == Some(deleting + 48)
        && branch(deleting + 36, w[9], 0xeb) == Some(release)
        && branch(plain + 36, other[9].word, 0xeb) == Some(release)
        && w[10] == 0xe3a0_3000
        && w[11] == 0xe584_3008
        && w[12] == 0xe1a0_0004
        && branch(deleting + 52, w[13], 0xeb).is_some()
        && branch(deleting + 52, w[13], 0xeb) == branch(plain + 52, other[13].word, 0xeb)
        && w[14] == 0xe1a0_0004
        && other[15].word == 0xe8bd_8010
        && w[15] == 0xe3a0_100c
        && branch(deleting + 64, w[16], 0xeb) == Some(delete)
        && w[17] == 0xe1a0_0004
        && w[18] == 0xe8bd_8010)
}

/// Some builds outline the pollable-event notification and deque append.
/// Identify that complete helper, including its fast append, overflow path
/// and stack-canary exit, before accepting its direct event argument.
fn outlined_queue(elf: &Elf, start: u32, imports: &BTreeMap<String, u32>) -> Result<bool> {
    let w = |offset| elf.read(start + offset);
    let Some((2, 4, end)) = load(w(52)?) else { return Ok(false) };
    let Some((3, 4, current)) = load(w(56)?) else { return Ok(false) };
    let queue = immediate(w(132)?);
    Ok(current == queue + 24
        && end == queue + 32
        && load(w(0)?).is_some_and(|(rd, base, _)| rd == 2 && base == 15)
        && load(w(4)?).is_some_and(|(rd, base, _)| rd == 3 && base == 15)
        && w(8)? == 0xe92d_4030
        && w(12)? == 0xe1a0_4000
        && w(16)? == 0xe08f_2002
        && w(20)? == 0xe24d_d00c
        && w(24)? == 0xe1a0_5001
        && w(28)? == 0xe792_3003
        && load(w(32)?).is_some_and(|(rd, base, _)| rd == 0 && base == 0)
        && w(36)? == 0xe593_3000
        && w(40)? == 0xe58d_3004
        && w(44)? == 0xe3a0_3000
        && branch(start + 48, w(48)?, 0xeb) == imports.get("PR_SetPollableEvent").copied()
        && w(60)? == 0xe58d_5000
        && w(64)? == 0xe242_2004
        && w(68)? == 0xe153_0002
        && branch(start + 72, w(72)?, 0x0a) == Some(start + 128)
        && w(76)? == 0xe483_5004
        && w(80)? == 0xe584_3000 | current
        && load(w(84)?).is_some_and(|(rd, base, _)| rd == 2 && base == 15)
        && load(w(88)?).is_some_and(|(rd, base, _)| rd == 3 && base == 15)
        && w(92)? == 0xe08f_2002
        && w(96)? == 0xe792_3003
        && w(100)? == 0xe593_2000
        && w(104)? == 0xe59d_3004
        && w(108)? == 0xe033_2002
        && w(112)? == 0xe3a0_3000
        && branch(start + 116, w(116)?, 0x1a) == Some(start + 144)
        && w(120)? == 0xe28d_d00c
        && w(124)? == 0xe8bd_8030
        && w(128)? == 0xe1a0_100d
        && w(132)? & 0xffff_f000 == 0xe284_0000
        && branch(start + 136, w(136)?, 0xeb).is_some()
        && branch(start + 140, w(140)?, 0xea) == Some(start + 84)
        && branch(start + 144, w(144)?, 0xeb) == imports.get("__stack_chk_fail").copied())
}

fn event_queue(elf: &Elf, attached: u32, object: u32, imports: &BTreeMap<String, u32>) -> Result<(u32, u32, bool)> {
    let indirect = attached + 76;
    if branch(attached + 60, elf.read(attached + 60)?, 0xeb) == imports.get("PR_SetPollableEvent").copied()
        && elf.read(attached + 64)? == 0xe1a0_100d
    {
        if let Some(queue) = branch(indirect, elf.read(indirect)?, 0xeb) {
            return Ok((indirect, queue, true));
        }
    }
    let saved = (elf.read(attached + 36)? >> 12) & 15;
    let direct = attached + 64;
    if elf.read(attached + 36)? & 0xffff_0fff == 0xe1a0_0000
        && (4..=11).contains(&saved)
        && elf.read(attached + 56)? == 0xe1a0_1000 | saved
        && elf.read(attached + 60)? == 0xe1a0_0000 | object
    {
        if let Some(queue) = branch(direct, elf.read(direct)?, 0xeb) {
            if outlined_queue(elf, queue, imports)? {
                return Ok((direct, queue, false));
            }
        }
    }
    device("detached sensors: unidentified native event queue arguments")
}

fn named_function(elf: &Elf, arm: &Arm, text: &[u8], label: &str) -> Result<u32> {
    let text = super::discovery::string_address(elf, text)
        .ok_or_else(|| crate::Error::Device(format!("detached sensors: missing unique {label} diagnostic")))?;
    unique(referencing_functions(elf, arm, text), label)
}

/// The empty 0x83 frame goes straight to SendMessage, never through a
/// controller state or an HVAC event queue. Its payload length is zero:
/// nine is the complete framed message's length, including header and CRC.
fn reporter_tick(elf: &Elf, arm: &Arm, imports: &BTreeMap<String, u32>) -> Result<u32> {
    let send = named_function(elf, arm, SEND_UNINITIALIZED, "backplate SendMessage")?;
    let mut callers = BTreeSet::new();
    for section in elf.sections.iter().filter(|s| s.kind == 1 && s.flags & 4 != 0) {
        for offset in (section.offset..section.offset + section.size.saturating_sub(3)).step_by(4) {
            let at = section.address + (offset - section.offset) as u32;
            if branch(at, word(elf.data, offset)?, 0xeb) == Some(send) {
                if let Some(start) = arm.enclosing(at) {
                    callers.insert(start);
                }
            }
        }
    }
    let stack_fail = imports.get("__stack_chk_fail").copied();
    let mut found = Vec::new();
    let mut equivalent = Vec::new();
    for start in callers {
        let Ok(code) = arm.body(start) else { continue };
        if code.len() > 40 {
            continue;
        }
        let sends: Vec<_> =
            code.iter().enumerate().filter(|(_, i)| branch(i.address, i.word, 0xeb) == Some(send)).collect();
        let [(send_at, _)] = sends[..] else { continue };
        if code.len() >= 27 && send_at == 14 && stack_fail.is_some() {
            let w: Vec<_> = code.iter().map(|i| i.word).collect();
            if w[0] == 0xe52d_e004
                && w[1] == 0xe3a0_c000
                && w[2] == 0xe24d_d01c
                && load(w[3]).is_some_and(|(rd, base, _)| rd == 14 && base == 15)
                && w[4] == 0xe3a0_3009
                && w[5] == 0xe28d_2008
                && w[6] == 0xe58d_c000
                && w[7] == 0xe3a0_1083
                && load(w[8]).is_some_and(|(rd, base, _)| rd == 12 && base == 15)
                && w[9] == 0xe08f_e00e
                && w[10] == 0xe79e_c00c
                && w[11] == 0xe59c_c000
                && w[12] == 0xe58d_c014
                && w[13] == 0xe3a0_c000
                && load(w[15]).is_some_and(|(rd, base, _)| rd == 2 && base == 15)
                && load(w[16]).is_some_and(|(rd, base, _)| rd == 3 && base == 15)
                && w[17] == 0xe08f_2002
                && w[18] == 0xe792_3003
                && w[19] == 0xe593_2000
                && w[20] == 0xe59d_3014
                && w[21] == 0xe033_2002
                && w[22] == 0xe3a0_3000
                && branch(start + 92, w[23], 0x1a) == Some(start + 104)
                && w[24] == 0xe28d_d01c
                && w[25] == 0xe49d_f004
                && branch(start + 104, elf.read(start + 104)?, 0xeb) == stack_fail
            {
                equivalent.push(start);
                continue;
            }
        }
        let before = &code[..send_at];
        let calls = calls(arm, start)?;
        if calls.iter().any(|&call| call != send && Some(call) != stack_fail)
            || !before.iter().any(|i| i.word == 0xe3a0_1083)
            || !before.iter().any(|i| i.word == 0xe3a0_3009)
            || !before.iter().any(|i| i.word == 0xe3a0_2000)
            || !before.iter().any(|i| i.word == 0xe58d_2000)
            || !before.iter().any(|i| i.word == 0xe28d_2008)
            || before.iter().any(|i| i.writes.iter().any(|r| r == "r0"))
        {
            continue;
        }
        found.push(start);
    }
    // These complete wrappers perform the same zero-payload send and only
    // stack-canary bookkeeping. Their PC-relative canary literals can differ
    // when the compiler emits duplicate native methods.
    if found.is_empty() && !equivalent.is_empty() {
        return Ok(equivalent[0]);
    }
    unique(found, "empty MCU reporter keepalive")
}

/// Find Run's two attachment branches, and its native transmit cadence.
/// UART registration and its GoingIdle read guard are deliberately unchanged.
fn keepalive(
    elf: &Elf,
    arm: &Arm,
    read: u32,
    attached_field: u32,
    imports: &BTreeMap<String, u32>,
) -> Result<Keepalive> {
    let start = named_function(elf, arm, RUN_EXIT, "backplate Run")?;
    let code = arm.full_code(start)?;
    let mut receiver = Vec::new();
    for window in code.windows(2) {
        if branch(window[1].address, window[1].word, 0xeb) == Some(read) {
            if let Some((0, object, controller)) = load(window[0].word) {
                receiver.push((object, controller));
            }
        }
    }
    let (object, controller) = unique(receiver, "Run's native receiver object")?;
    require((4..=11).contains(&object), "Run receiver is not in a saved register")?;
    let mut guards = Vec::new();
    for window in code.windows(3) {
        let Some(getter) = branch(window[0].address, window[0].word, 0xeb) else { continue };
        if window[1].word != 0xe350_0000 || !matches!(window[2].word >> 24, 0x0a | 0x1a) {
            continue;
        }
        let Ok(getter) = arm.body(getter) else { continue };
        if getter.len() != 2 || load(getter[0].word) != Some((0, 0, attached_field)) || getter[1].word != 0xe12f_ff1e {
            continue;
        }
        let gate = window[2].address;
        let target = destination(gate, window[2].word);
        let (attached, poll) = if window[2].word >> 24 == 0x1a { (target, gate + 4) } else { (gate + 4, target) };
        // Each call is fed the same controller pointer; intervening calls
        // could replace r0 and make an apparently similar guard unrelated.
        let preparation = code.iter().rev().find(|i| {
            i.address < window[0].address
                && window[0].address - i.address <= 96
                && load(i.word) == Some((0, object, controller))
        });
        if preparation.is_none_or(|load| {
            code.iter().any(|i| {
                i.address > load.address && i.address < window[0].address && matches!(i.name.as_str(), "bl" | "blx")
            })
        }) {
            continue;
        }
        guards.push((gate, attached, poll));
    }
    require(
        guards.len() == 2 && guards[0].1 == guards[1].1 && guards[0].2 == guards[1].2,
        "Run does not have two matching attachment guards",
    )?;
    let clock = imports
        .get("PR_IntervalNow")
        .copied()
        .ok_or_else(|| crate::Error::Device("detached sensors: missing native interval clock".into()))?;
    let mut cadence = Vec::new();
    for window in code.windows(2) {
        if window[0].address < guards[0].1 || load(window[0].word) != Some((0, object, controller)) {
            continue;
        }
        let Some(call) = branch(window[1].address, window[1].word, 0xeb) else { continue };
        let Ok(body) = arm.body(call) else { continue };
        if body.len() < 8
            || body[1].word != 0xe1a0_4000
            || branch(body[2].address, body[2].word, 0xeb) != Some(clock)
            || body[5].word != 0xe040_0002
            || body[6].word != 0xe150_0003
        {
            continue;
        }
        let ordinary = body.len() == 12
            && body[0].word == 0xe92d_4010
            && body[7].word == 0x98bd_8010
            && body[8].word == 0xe1a0_0004
            && body[9].word == 0xe3a0_1047
            && body[10].word == 0xe8bd_4010
            && branch(body[11].address, body[11].word, 0xea).is_some();
        let outlined = if body.len() == 17
            && body[0].word == 0xe92d_4070
            && body[7].word == 0x98bd_8070
            && body[8].word == 0xe3a0_0008
            && branch(body[9].address, body[9].word, 0xeb) == imports.get("_Znwj").copied()
            && body[10].word == 0xe3a0_1047
            && body[11].word == 0xe1a0_5000
            && body[13].word == 0xe1a0_1005
            && body[14].word == 0xe1a0_0004
            && body[15].word == 0xe8bd_4070
        {
            match (branch(body[12].address, body[12].word, 0xeb), branch(body[16].address, body[16].word, 0xea)) {
                (Some(constructor), Some(queue)) => {
                    let constructor = arm.body(constructor)?;
                    constructor.len() == 8
                        && load(constructor[0].word).is_some_and(|(rd, base, _)| rd == 2 && base == 15)
                        && load(constructor[1].word).is_some_and(|(rd, base, _)| rd == 12 && base == 15)
                        && constructor[2].word == 0xe08f_2002
                        && constructor[3].word == 0xe792_200c
                        && constructor[4].word == 0xe580_1004
                        && constructor[5].word == 0xe282_2008
                        && constructor[6].word == 0xe580_2000
                        && constructor[7].word == 0xe12f_ff1e
                        && outlined_queue(elf, queue, imports)?
                }
                _ => false,
            }
        } else {
            false
        };
        if !ordinary && !outlined {
            continue;
        }
        let (Some((2, 4, last)), Some((3, 4, period))) = (load(body[3].word), load(body[4].word)) else { continue };
        cadence.push((last, period));
    }
    let (last_tx, period) = unique(cadence, "native reporter keepalive cadence")?;
    let quiet_text = super::discovery::string_address(elf, QUIET_READ)
        .ok_or_else(|| crate::Error::Device("detached sensors: missing quiet-mode receive diagnostic".into()))?;
    let quiet_references = referencing_instructions(elf, quiet_text);
    let mut quiet = Vec::new();
    for window in arm.full_code(read)?.windows(3) {
        let Some((rd, rn, field)) = load(window[0].word) else { continue };
        if rn != 0 || window[1].word != 0xe350_0001 | rd << 16 {
            continue;
        }
        let Some(target) = branch(window[2].address, window[2].word, 0x0a) else { continue };
        if quiet_references.iter().any(|&reference| reference >= target && reference - target < 48) {
            quiet.push(field);
        }
    }
    for window in arm.full_code(read)?.windows(5) {
        let Some((rd, 0, field)) = load(window[0].word) else { continue };
        // The initial flag load may be scheduled before the saved-register
        // prologue; neither intervening instruction may replace that flag.
        if rd == 4
            || window[1].word != 0xe92d_4070
            || window[2].word != 0xe1a0_4000
            || window[3].word != 0xe350_0001 | rd << 16
        {
            continue;
        }
        let Some(target) = branch(window[4].address, window[4].word, 0x0a) else { continue };
        if quiet_references.iter().any(|&reference| reference >= target && reference - target < 48) {
            quiet.push(field);
        }
    }
    Ok(Keepalive {
        gates: [guards[0].0, guards[1].0],
        tick: reporter_tick(elf, arm, imports)?,
        attached: guards[0].1,
        poll: guards[0].2,
        object,
        controller,
        last_tx,
        period,
        clock,
        quiet: unique(quiet, "MCU quiet flag")?,
    })
}

/// Identify the exact verified-frame gate, without relying on a device address.
pub fn discover(stock: &[u8]) -> Result<Sites> {
    let elf = Elf::parse(stock)?;
    let arm = Arm::new(&elf)?;
    let imports = imported(&elf)?;
    let text = super::discovery::string_address(&elf, READ_ERROR)
        .ok_or_else(|| crate::Error::Device("detached sensors: missing unique HandleRead diagnostic".into()))?;
    let read = unique(referencing_functions(&elf, &arm, text), "backplate HandleRead")?;
    let handlers = handlers(&elf, &arm)?;
    let dispatch = dispatcher(&elf, &arm, &handlers)?;
    let events = events(&elf, &arm, dispatch, &handlers)?;
    let code = arm.full_code(read)?;
    let end = code.last().ok_or_else(|| crate::Error::Device("empty backplate HandleRead".into()))?.address + 4;
    let mut found = Vec::new();
    for (index, instruction) in code.iter().enumerate().skip(3) {
        let Some((scratch, object, attached_field)) = load(instruction.word) else { continue };
        if !matches!(scratch, 0..=3 | 12) || !(4..=11).contains(&object) {
            continue;
        }
        let at = instruction.address;
        if code[index - 3].address + 12 != at
            || branch(at - 12, code[index - 3].word, 0xeb).is_none()
            || elf.read(at - 8)? != 0xe350_0000
            || branch(at - 4, elf.read(at - 4)?, 0x1a).is_none()
            || elf.read(at + 4)? != 0xe350_0001 | scratch << 16
        {
            continue;
        }
        let gate = at + 8;
        let Some(attached) = branch(gate, elf.read(gate)?, 0x0a).filter(|&target| (read..end).contains(&target)) else {
            continue;
        };
        let reject = gate + 4;
        let Some((0, base, frame)) = load(elf.read(attached)?) else { continue };
        if base != object {
            continue;
        }
        let Some(getter) = branch(attached + 4, elf.read(attached + 4)?, 0xeb) else { continue };
        let getter = arm.body(getter)?;
        if getter.len() != 2 || getter[0].word & 0xffff_f000 != 0xe280_0000 || getter[1].word != 0xe12f_ff1e {
            continue;
        }
        let type_load = elf.read(attached + 8)?;
        if type_load & 0xffff_f0f0 != 0xe1d0_00b0 {
            continue;
        }
        let wire_type = immediate(getter[0].word) + ((type_load >> 4) & 0xf0) + (type_load & 15);
        if wire_type > 255 {
            continue;
        }
        let Some(mapper) = branch(attached + 12, elf.read(attached + 12)?, 0xeb) else { continue };
        if elf.read(attached + 16)? & 0xffff_0fff != 0xe250_0000
            || branch(attached + 20, elf.read(attached + 20)?, 0x0a) != Some(reject)
            || load(elf.read(attached + 44)?) != Some((1, object, frame))
            || branch(attached + 52, elf.read(attached + 52)?, 0xeb).is_none()
        {
            continue;
        }
        // The original rejection notifies its observer, frees this exact
        // raw-frame object, and clears its field. That cleanup is reused.
        if load(elf.read(reject)?).is_none_or(|(rd, rn, _)| rd != 0 || rn != object)
            || elf.read(reject + 4)? != 0xe350_0000
            || branch(reject + 8, elf.read(reject + 8)?, 0x0a) != Some(reject + 24)
            || elf.read(reject + 12)? != 0xe590_3000
            || elf.read(reject + 16)? != 0xe593_3004
            || elf.read(reject + 20)? != 0xe12f_ff33
            || load(elf.read(reject + 24)?) != Some((0, object, frame))
            || branch(reject + 28, elf.read(reject + 28)?, 0xeb).is_none()
            || elf.read(reject + 32)? != 0xe3a0_3000
            || elf.read(reject + 36)? != 0xe580_3000 | object << 16 | frame
        {
            continue;
        }
        event_ownership(&elf, &arm, attached, &imports)?;
        let (queue_gate, queue, queue_indirect) = event_queue(&elf, attached, object, &imports)?;
        found.push(Sites {
            gate,
            attached,
            reject,
            messages: wire_types(&elf, &arm, mapper, &events)?,
            object,
            scratch,
            frame,
            wire_type,
            original: elf.read(gate)?,
            queue_gate,
            queue,
            queue_indirect,
            dispatch,
            attached_field,
            keepalive: keepalive(&elf, &arm, read, attached_field, &imports)
                .map_err(|e| crate::Error::Device(format!("detached keepalive discovery: {e}")))?,
            sleep: sleep::discover(stock)
                .map_err(|e| crate::Error::Device(format!("detached sleep discovery: {e}")))?,
            startup: startup::discover(&elf, &arm, mapper, &imports, reporter_tick(&elf, &arm, &imports)?)?,
            ambient: ambient::discover(&elf, &arm, &imports)?,
        });
    }
    require(found.len() == 1, format!("{} verified receive gates, expected one", found.len()))?;
    let sites = found.remove(0);
    require(
        sites.sleep.attached_field == sites.attached_field && sites.sleep.quiet_field == sites.keepalive.quiet,
        "receive and sleep paths disagree about attachment or quiet state",
    )?;
    Ok(sites)
}

fn encoded_branch(from: u32, to: u32, opcode: u32) -> Result<u32> {
    let delta = to as i64 - from as i64 - 8;
    require(delta % 4 == 0 && (-(1 << 25)..(1 << 25)).contains(&delta), "ARM branch out of range or unaligned")?;
    Ok(opcode | ((delta >> 2) as u32 & 0xff_ffff))
}

fn compare_measurements(code: &mut Vec<u32>, register: u32, sites: &Sites) -> Result<()> {
    let types: BTreeSet<_> = sites.messages.values().copied().collect();
    require(!types.is_empty(), "empty measurement allowlist")?;
    for (index, raw) in types.into_iter().enumerate() {
        require(raw <= 255, "measurement type cannot be encoded as an ARM immediate")?;
        // Subsequent CMPNE instructions retain EQ once any type matched.
        code.push(if index == 0 { 0xe350_0000 } else { 0x1350_0000 } | register << 16 | u32::from(raw));
    }
    Ok(())
}

fn half_load(register: u32, offset: u32) -> u32 {
    0xe1d0_00b0 | register << 16 | register << 12 | (offset & 0xf0) << 4 | (offset & 15)
}

fn trampoline(address: u32, sites: &Sites) -> Result<Vec<u8>> {
    let mut code = vec![
        // The original cmp's EQ flags preserve the attached path exactly.
        encoded_branch(address, sites.attached, 0x0a00_0000)?,
        0xe590_0000 | sites.object << 16 | sites.scratch << 12 | sites.frame,
        half_load(sites.scratch, sites.wire_type),
    ];
    compare_measurements(&mut code, sites.scratch, sites)?;
    code.push(0x1350_0000 | sites.scratch << 16 | u32::from(sites.startup.reply));
    let at = address + 4 * code.len() as u32;
    code.push(encoded_branch(at, sites.attached, 0x0a00_0000)?);
    code.push(encoded_branch(at + 4, sites.reject, 0xea00_0000)?);
    Ok(code.into_iter().flat_map(u32::to_le_bytes).collect())
}

/// Run drains its controller queue only while attached. An off-base sensor
/// event dispatches immediately, using the original native event and its
/// deleting destructor. No unrelated queued operation can run this way.
fn dispatch_trampoline(address: u32, sites: &Sites, startup: u32) -> Result<Vec<u8>> {
    let mut code = vec![
        0xe590_c000 | sites.object << 16 | sites.attached_field,
        0xe35c_0001,
        encoded_branch(address + 8, sites.queue, 0x0a00_0000)?,
        0xe92d_4070, // push {r4,r5,r6,lr}: stack stays eight-byte aligned
        0xe1a0_6000 | sites.object,
        if sites.queue_indirect { 0xe591_5000 } else { 0xe1a0_5001 }, // event from the native queue argument
        0xe596_c000 | sites.frame,
        half_load(12, sites.wire_type),
    ];
    code.push(0xe35c_0000 | u32::from(sites.startup.reply));
    let handshake = code.len();
    code.push(0);
    // Recheck after wrapper creation: the physical base may have detached
    // between the first receive gate and this call.
    compare_measurements(&mut code, 12, sites)?;
    let rejected = code.len();
    code.push(0);
    code.extend([0xe1a0_0006, 0xe1a0_1005]);
    let call = address + 4 * code.len() as u32;
    code.push(encoded_branch(call, sites.dispatch, 0xeb00_0000)?);
    let dispatched = code.len();
    code.push(0);
    let start = address + 4 * code.len() as u32;
    code[handshake] = encoded_branch(address + 4 * handshake as u32, start, 0x0a00_0000)?;
    code.extend([0xe1a0_0006, 0xe1a0_1005]);
    code.push(encoded_branch(address + 4 * code.len() as u32, startup, 0xeb00_0000)?);
    let cleanup = address + 4 * code.len() as u32;
    code[rejected] = encoded_branch(address + 4 * rejected as u32, cleanup, 0x1a00_0000)?;
    code[dispatched] = encoded_branch(address + 4 * dispatched as u32, cleanup, 0xea00_0000)?;
    code.extend([
        0xe1a0_0005,
        0xe595_3000,
        0xe593_3004,
        0xe12f_ff33, // the native destructor releases both frame reference and event
        0xe8bd_8070,
    ]);
    Ok(code.into_iter().flat_map(u32::to_le_bytes).collect())
}

/// Both Run branches arrive with the real GetAttached result in their flags.
/// Attached operation keeps its queue/state housekeeping. Detached operation
/// only refreshes the MCU reporter, at the existing native transmit cadence.
fn keepalive_trampoline(address: u32, sites: &Keepalive) -> Result<Vec<u8>> {
    let mut code = vec![
        encoded_branch(address, sites.attached, 0x1a00_0000)?,
        0xe92d_503f, // push {r0-r5,r12,lr}: preserve loop and eight-byte alignment
        0xe590_4000 | sites.object << 16 | sites.controller,
        0xe594_1000 | sites.quiet,
        0xe351_0000,
        0,
    ];
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.clock, 0xeb00_0000)?);
    code.extend([0xe594_1000 | sites.last_tx, 0xe594_2000 | sites.period, 0xe040_1001, 0xe151_0002]);
    let cadence = code.len();
    code.extend([0, 0xe1a0_0004]);
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.tick, 0xeb00_0000)?);
    let restore = address + 4 * code.len() as u32;
    code[5] = encoded_branch(address + 20, restore, 0x1a00_0000)?;
    code[cadence] = encoded_branch(address + 4 * cadence as u32, restore, 0x9a00_0000)?;
    code.extend([0xe8bd_503f, encoded_branch(restore + 4, sites.poll, 0xea00_0000)?]);
    Ok(code.into_iter().flat_map(u32::to_le_bytes).collect())
}

/// Extend the linked screen's RX segment; setup records all edits in its journal.
pub fn patch(stock: &[u8], output: &mut Vec<u8>) -> Result<Sites> {
    let sites = discover(stock)?;
    let elf = Elf::parse(stock)?;
    let hook = elf.offset(sites.gate)?;
    require(bytes(output, hook - 8, 12)? == bytes(stock, hook - 8, 12)?, "the original receive gate changed")?;
    for address in [sites.queue_gate, sites.keepalive.gates[0], sites.keepalive.gates[1]] {
        let at = elf.offset(address)?;
        require(word(output, at)? == word(stock, at)?, "a native sensor hook site changed")?;
    }
    let phoff = word(output, 28)? as usize;
    let stride = half(output, 42)? as usize;
    require(stride == 32, "unsupported program header size")?;
    let mut segments = Vec::new();
    for index in 0..half(output, 44)? as usize {
        let at = phoff + index * stride;
        let offset = word(output, at + 4)? as usize;
        let size = word(output, at + 16)? as usize;
        if word(output, at)? == 1
            && word(output, at + 24)? == 5
            && offset >= stock.len()
            && offset.checked_add(size) == Some(output.len())
            && word(output, at + 20)? as usize == size
        {
            segments.push((at, offset, word(output, at + 8)?));
        }
    }
    let (header, offset, base) = unique(segments, "linked screen RX segment")?;
    let start = align(output.len(), 4)?;
    let relative = u32::try_from(start - offset)
        .map_err(|_| crate::Error::Device("detached sensor payload offset overflow".into()))?;
    let address = base
        .checked_add(relative)
        .ok_or_else(|| crate::Error::Device("detached sensor payload address overflow".into()))?;
    let mut code = trampoline(address, &sites)?;
    let startup_address = address + code.len() as u32;
    code.extend(startup::append(startup_address, &sites.startup)?);
    let dispatch_address = address + code.len() as u32;
    code.extend(dispatch_trampoline(dispatch_address, &sites, startup_address)?);
    let keepalive_address = address + code.len() as u32;
    code.extend(keepalive_trampoline(keepalive_address, &sites.keepalive)?);
    let (sleep_code, sleep_edits) = sleep::append(stock, &sites.sleep, address + code.len() as u32)?;
    for &(site, _) in &sleep_edits {
        let at = elf.offset(site)?;
        require(word(output, at)? == word(stock, at)?, "a native sleep hook site changed")?;
    }
    code.extend(sleep_code);
    let (ambient_code, (ambient_site, ambient_redirect)) =
        ambient::append(address + code.len() as u32, &sites.ambient)?;
    let ambient_offset = elf.offset(ambient_site)?;
    require(word(output, ambient_offset)? == word(stock, ambient_offset)?, "the native ambient light store changed")?;
    code.extend(ambient_code);
    let size = u32::try_from(start - offset + code.len())
        .map_err(|_| crate::Error::Device("detached sensor payload size overflow".into()))?;
    let redirect = encoded_branch(sites.gate, address, 0xea00_0000)?;
    let mut edits = vec![(hook, redirect)];
    edits.push((ambient_offset, ambient_redirect));
    edits.push((elf.offset(sites.queue_gate)?, encoded_branch(sites.queue_gate, dispatch_address, 0xeb00_0000)?));
    for gate in sites.keepalive.gates {
        edits.push((elf.offset(gate)?, encoded_branch(gate, keepalive_address, 0xea00_0000)?));
    }
    for (site, value) in sleep_edits {
        edits.push((elf.offset(site)?, value));
    }
    output.resize(start, 0);
    output.extend(code);
    for at in [header + 16, header + 20] {
        output[at..at + 4].copy_from_slice(&size.to_le_bytes());
    }
    for (at, value) in edits {
        output[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(sites)
}

#[cfg(test)]
mod tests {
    use super::handler_arguments;

    #[test]
    fn handler_argument_moves_preserve_values_in_either_order() {
        assert!(handler_arguments(0xe1a0_0006, 0xe1a0_1004));
        assert!(handler_arguments(0xe1a0_1004, 0xe1a0_0006));
        // The first assignment must not replace the second one's source.
        assert!(!handler_arguments(0xe1a0_0006, 0xe1a0_1000));
        assert!(!handler_arguments(0xe1a0_1004, 0xe1a0_0001));
        assert!(!handler_arguments(0xe1a0_0006, 0xe1a0_0004));
        assert!(!handler_arguments(0x11a0_1004, 0xe1a0_0006));
        assert!(!handler_arguments(0xe1a0_1084, 0xe1a0_0006));
    }
}
