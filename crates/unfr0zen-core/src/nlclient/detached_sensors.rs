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
                let safe = first & 0xffff_fff0 == 0xe1a0_0000
                    && second & 0xffff_fff0 == 0xe1a0_1000
                    && elf.read(case + 12)? & 0xffff_0fff == 0xe1a0_0000;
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
    require(
        destructor_calls.len() == 2 && Some(destructor_calls[1]) == delete,
        "unidentified native event deleting destructor",
    )?;
    require(
        arm.body(destructor)?.iter().any(|i| i.word == 0xe3a0_100c)
            && calls(arm, destructor_calls[0])?.iter().any(|&target| Some(target) == release),
        "native event destructor does not release its frame and allocation",
    )?;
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
    for start in callers {
        let Ok(code) = arm.body(start) else { continue };
        if code.len() > 40 {
            continue;
        }
        let sends: Vec<_> =
            code.iter().enumerate().filter(|(_, i)| branch(i.address, i.word, 0xeb) == Some(send)).collect();
        let [(send_at, _)] = sends[..] else { continue };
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
        if body.len() != 12
            || body[0].word != 0xe92d_4010
            || body[1].word != 0xe1a0_4000
            || branch(body[2].address, body[2].word, 0xeb) != Some(clock)
            || body[5].word != 0xe040_0002
            || body[6].word != 0xe150_0003
            || body[7].word != 0x98bd_8010
            || body[8].word != 0xe1a0_0004
            || body[9].word != 0xe3a0_1047
            || body[10].word != 0xe8bd_4010
            || branch(body[11].address, body[11].word, 0xea).is_none()
        {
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
            || branch(attached + 76, elf.read(attached + 76)?, 0xeb).is_none()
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
        require(
            branch(attached + 60, elf.read(attached + 60)?, 0xeb) == imports.get("PR_SetPollableEvent").copied()
                && elf.read(attached + 64)? == 0xe1a0_100d,
            "unidentified native event queue arguments",
        )?;
        let queue_gate = attached + 76;
        let queue = branch(queue_gate, elf.read(queue_gate)?, 0xeb)
            .ok_or_else(|| crate::Error::Device("detached sensors: missing native event queue call".into()))?;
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
        0xe591_5000, // event = *the native queue argument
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
