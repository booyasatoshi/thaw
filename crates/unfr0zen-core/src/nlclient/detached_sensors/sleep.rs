//! Retain the MCU's sensor wake contract when its physical base is absent.
//!
//! The native sleep preparation skips a detached controller. Its sensor wake
//! settings can still be applied without its thermal tables, wiring state,
//! safety temperatures, MCU mode, or mixed controller event queue.
use super::{branch, device, encoded_branch, immediate, load, named_function, require, unique, Arm, Elf, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const QUIET: &[u8] = b"backplate controller: sending quiet message (max_sleep_seconds: %u)\0";
const MASK: &[u8] = b"backplate controller: sending set wakeup mask %04x\0";
const SEND: &[u8] = b"backplate controller: SendMessage called with uninitialized serial fd, probably simulating\0";
const CONFIG_SIZE: u32 = 744;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(super) struct Sites {
    pub gate: u32,
    pub prepare: u32,
    pub wake_mask: u32,
    pub quiet: u32,
    pub thresholds: Vec<Threshold>,
    original: u32,
    owner: u32,
    controller: u32,
    config: u32,
    model: u32,
    pub(super) quiet_field: u32,
    pub(super) attached_field: u32,
    communicator: u32,
    serial_fd: u32,
    ready: u32,
    veto: u32,
    memcpy: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(super) struct Threshold {
    pub enabled_field: u32,
    pub message: u32,
    pub sender: u32,
}

fn callers(elf: &Elf, arm: &Arm, target: u32) -> Result<Vec<(u32, u32)>> {
    let mut found = Vec::new();
    for section in elf.sections.iter().filter(|s| s.kind == 1 && s.flags & 4 != 0) {
        for at in (section.address..section.address + section.size.saturating_sub(3) as u32).step_by(4) {
            if branch(at, elf.read(at)?, 0xeb) == Some(target) {
                if let Some(start) = arm.enclosing(at) {
                    found.push((at, start));
                }
            }
        }
    }
    Ok(found)
}

fn sender(elf: &Elf, arm: &Arm, start: u32, send: u32, message: u32, length: u32) -> Result<()> {
    let code = arm.body(start)?;
    let sends: Vec<_> =
        code.iter().enumerate().filter(|(_, i)| branch(i.address, i.word, 0xeb) == Some(send)).collect();
    let [(index, _)] = sends[..] else {
        return device(format!("detached sleep: command {message:#x} sender {start:#x} is not singular"));
    };
    let before = &code[index.saturating_sub(12)..index];
    require(
        before.iter().any(|i| i.word == 0xe3a0_1000 | message) && before.iter().any(|i| i.word == 0xe3a0_3000 | length),
        format!("unverified detached sleep sensor command {message:#x}"),
    )?;
    // There must be no second message path hidden in this routine.
    require(
        !code.iter().any(|i| branch(i.address, i.word, 0xea) == Some(send)),
        "detached sleep sender has an extra message tail",
    )?;
    // Reading every call target here also rejects a target outside the ELF.
    require(elf.text(start), "detached sleep sender is not executable")
}

/// A sleep application may inline a threshold payload even when the same
/// native sender remains callable elsewhere. Match both complete payload
/// shapes and their shared scalar getters before reusing that sender.
#[allow(clippy::too_many_arguments)]
fn inlined_threshold(
    elf: &Elf,
    arm: &Arm,
    start: u32,
    object: u32,
    model_register: u32,
    model: u32,
    send: u32,
    message: u32,
    imports: &BTreeMap<String, u32>,
) -> Result<Option<u32>> {
    let read = |offset| elf.read(start + offset);
    let (getters, length) = match message {
        0xb5 => {
            let Some(getter) = branch(start + 4, read(4)?, 0xeb) else { return Ok(None) };
            let payload = immediate(read(16)?);
            if read(0)? != 0xe1a0_0000 | model_register
                || read(8)? != 0xe3a0_3000
                || read(12)? & 0xffff_f0f0 != 0xe1cd_00b0
                || ((read(12)? >> 4) & 0xf0) + (read(12)? & 15) != payload + 7
                || read(16)? & 0xffff_f000 != 0xe28d_2000
                || read(20)? != 0xe58d_3000
                || read(24)? != 0xe3a0_10b5
                || read(28)? != 0xe3a0_300b
                || read(32)? != 0xe1a0_0000 | object
                || branch(start + 36, read(36)?, 0xeb) != Some(send)
                || branch(start + 40, read(40)?, 0xea).is_none()
            {
                return Ok(None);
            }
            (vec![getter], 11)
        }
        0xb8 => {
            let Some(first) = branch(start + 4, read(4)?, 0xeb) else { return Ok(None) };
            let Some(second) = branch(start + 20, read(20)?, 0xeb) else { return Ok(None) };
            let temporary = (read(16)? >> 12) & 15;
            let payload = immediate(read(16)?);
            if read(0)? != 0xe1a0_0000 | model_register
                || read(8)? & 0xffff_f0f0 != 0xe1cd_00b0
                || ((read(8)? >> 4) & 0xf0) + (read(8)? & 15) != payload + 7
                || read(12)? != 0xe1a0_0000 | model_register
                || read(16)? & 0xffff_0000 != 0xe28d_0000
                || !(4..=11).contains(&temporary)
                || temporary == object
                || temporary == model_register
                || read(24)? != 0xe3a0_3000
                || read(28)? != 0xe1c0_00b9 | temporary << 16
                || read(32)? != 0xe1a0_2000 | temporary
                || read(36)? != 0xe58d_3000
                || read(40)? != 0xe3a0_10b8
                || read(44)? != 0xe3a0_300d
                || read(48)? != 0xe1a0_0000 | object
                || branch(start + 52, read(52)?, 0xeb) != Some(send)
                || branch(start + 56, read(56)?, 0xea).is_none()
            {
                return Ok(None);
            }
            (vec![first, second], 13)
        }
        _ => return Ok(None),
    };
    for &getter in &getters {
        let body = arm.body(getter)?;
        require(
            body.len() == 2
                && load(body[0].word).is_some_and(|(rd, base, field)| rd == 0 && base == 0 && field <= CONFIG_SIZE - 4)
                && body[1].word == 0xe12f_ff1e,
            "inlined threshold getter is not a bounded native scalar read",
        )?;
    }
    let (expected, getter_calls, send_index, canary, stack, pop) = if message == 0xb5 {
        (
            vec![
                0,
                0,
                0xe92d_4010,
                0xe1a0_4000,
                0xe08f_2002,
                0xe24d_d018,
                0xe280_0000 | arm_immediate(model)?,
                0xe792_3003,
                0xe593_3000,
                0xe58d_3014,
                0xe3a0_3000,
                0,
                0xe3a0_c000,
                0xe1a0_1000,
                0xe3a0_300b,
                0xe28d_2008,
                0xe1cd_10bf,
                0xe1a0_0004,
                0xe3a0_10b5,
                0xe58d_c000,
                0,
            ],
            vec![11],
            20,
            20,
            24,
            0xe8bd_8010,
        )
    } else {
        (
            vec![
                0,
                0,
                0xe92d_4030,
                0xe280_5000 | arm_immediate(model)?,
                0xe08f_2002,
                0xe24d_d024,
                0xe1a0_4000,
                0xe1a0_0005,
                0xe792_3003,
                0xe593_3000,
                0xe58d_301c,
                0xe3a0_3000,
                0,
                0xe1a0_3000,
                0xe1a0_0005,
                0xe1cd_31b3,
                0,
                0xe3a0_c000,
                0xe1a0_1000,
                0xe3a0_300d,
                0xe28d_200c,
                0xe1cd_11b5,
                0xe1a0_0004,
                0xe3a0_10b8,
                0xe58d_c000,
                0,
            ],
            vec![12, 16],
            25,
            28,
            36,
            0xe8bd_8030,
        )
    };
    let mut matching = BTreeSet::new();
    for (_, candidate) in callers(elf, arm, send)? {
        let code = arm.body(candidate)?;
        let tail = expected.len();
        if code.len() != tail + 12
            || expected.iter().enumerate().any(|(index, &word)| word != 0 && code[index].word != word)
            || ![0, tail]
                .into_iter()
                .all(|index| load(code[index].word).is_some_and(|(rd, base, _)| rd == 2 && base == 15))
            || ![1, tail + 1]
                .into_iter()
                .all(|index| load(code[index].word).is_some_and(|(rd, base, _)| rd == 3 && base == 15))
            || getter_calls
                .iter()
                .zip(&getters)
                .any(|(&index, &getter)| branch(code[index].address, code[index].word, 0xeb) != Some(getter))
            || branch(code[send_index].address, code[send_index].word, 0xeb) != Some(send)
        {
            continue;
        }
        let exit = [0xe08f_2002, 0xe792_3003, 0xe593_2000, 0xe59d_3000 | canary, 0xe033_2002, 0xe3a0_3000];
        if exit.iter().enumerate().any(|(index, &word)| code[tail + 2 + index].word != word)
            || branch(code[tail + 8].address, code[tail + 8].word, 0x1a) != Some(code[tail + 11].address)
            || code[tail + 9].word != 0xe28d_d000 | stack
            || code[tail + 10].word != pop
            || branch(code[tail + 11].address, code[tail + 11].word, 0xeb) != imports.get("__stack_chk_fail").copied()
        {
            continue;
        }
        sender(elf, arm, candidate, send, message, length)?;
        matching.insert(candidate);
    }
    Ok(Some(unique(matching, "native sender equivalent to the inlined sensor threshold")?))
}

pub(super) fn discover(stock: &[u8]) -> Result<Sites> {
    let elf = Elf::parse(stock)?;
    let arm = Arm::new(&elf)?;
    let imports = super::super::discovery::imported(&elf)?;
    let memcpy = *imports.get("memcpy").ok_or_else(|| crate::Error::Device("detached sleep: no memcpy".into()))?;
    let send = named_function(&elf, &arm, SEND, "backplate sleep SendMessage")?;
    let quiet = named_function(&elf, &arm, QUIET, "MCU quiet sender")?;
    let mask_text = super::super::discovery::string_address(&elf, MASK)
        .ok_or_else(|| crate::Error::Device("detached sleep: no MCU wake mask diagnostic".into()))?;
    let mask_references = super::super::discovery::referencing_instructions(&elf, mask_text);
    let quiet_calls = callers(&elf, &arm, quiet)?;
    let mut masks = Vec::new();
    for &(call, _) in &quiet_calls {
        let Some(target) = branch(call - 8, elf.read(call - 8)?, 0xeb) else { continue };
        let Ok(body) = arm.body(target) else { continue };
        if body.iter().any(|i| mask_references.contains(&i.address)) {
            masks.push(target);
        }
    }
    let wake_mask = unique(masks, "MCU sensor wake mask called before quiet")?;
    sender(&elf, &arm, quiet, send, 0xa1, 11)?;
    sender(&elf, &arm, wake_mask, send, 0xa4, 11)?;
    let send_code = arm.full_code(send)?;
    let mut serial = Vec::new();
    for (index, window) in send_code.windows(4).enumerate() {
        // The clock result is recorded before looking up the serial port.
        // Some builds schedule that store before loading the communicator;
        // others keep the result in r3 and store it after the load.
        let receiver = match (load(window[0].word), load(window[1].word)) {
            (Some((0, base, communicator)), _) if window[1].word & 0xffff_f000 == 0xe580_3000 | base << 16 => {
                Some((base, communicator))
            }
            (_, Some((0, base, communicator)))
                if window[0].word & 0xffff_f000 == 0xe580_0000 | base << 16
                    && index > 0
                    && branch(send_code[index - 1].address, send_code[index - 1].word, 0xeb)
                        == imports.get("PR_IntervalNow").copied() =>
            {
                Some((base, communicator))
            }
            _ => None,
        };
        let Some((base, communicator)) = receiver else { continue };
        let Some(getter) = branch(window[2].address, window[2].word, 0xeb) else { continue };
        if !send_code.iter().take(4).any(|i| i.word == 0xe1a0_0000 | base << 12)
            || window[3].word & 0xffff_0fff != 0xe250_0000
        {
            continue;
        }
        let Ok(body) = arm.body(getter) else { continue };
        if body.len() == 2 && body[1].word == 0xe12f_ff1e {
            if let Some((0, 0, fd)) = load(body[0].word) {
                serial.push((communicator, fd));
            }
        }
    }
    let (communicator, serial_fd) = unique(serial, "sleep sender's checked serial descriptor")?;

    // The normal sleep application calls mask, then quiet, and sets its quiet
    // flag only after success. It also establishes the sensor model offset.
    let mut applications = Vec::new();
    for (call, start) in quiet_calls {
        if branch(call - 8, elf.read(call - 8)?, 0xeb) != Some(wake_mask)
            || elf.read(call + 4)? & 0xffff_0fff != 0xe250_0000
            || elf.read(call + 12)? != 0x03a0_3001
        {
            continue;
        }
        let mov = elf.read(call - 4)?;
        let object = mov & 15;
        let store = elf.read(call + 16)?;
        if mov & 0xffff_fff0 != 0xe1a0_0000
            || elf.read(call - 12)? != mov
            || store & 0xffff_f000 != 0x0580_3000 | object << 16
        {
            continue;
        }
        let code = arm.full_code(start)?;
        let mut models = Vec::new();
        for window in code.windows(5) {
            let add = window[0].word;
            let model = (add >> 12) & 15;
            if add & 0xffff_0000 == 0xe280_0000 | object << 16
                && window[1].word == 0xe3a0_2000 | arm_immediate(CONFIG_SIZE)?
                && window[3].word == 0xe1a0_0000 | model
                && branch(window[4].address, window[4].word, 0xeb) == Some(memcpy)
            {
                models.push((model, immediate(add)));
            }
        }
        let (model, offset) = unique(models, "sleep sensor model copy")?;
        let mut thresholds = Vec::new();
        for window in code.windows(4) {
            if window[0].word != 0xe1a0_0000 | model || window[2].word != 0xe350_0001 {
                continue;
            }
            let Some(getter) = branch(window[1].address, window[1].word, 0xeb) else { continue };
            let getter = arm.body(getter)?;
            if getter.len() != 2 || getter[1].word != 0xe12f_ff1e {
                continue;
            }
            let Some((0, 0, field)) = load(getter[0].word) else { continue };
            let message = match field {
                0 => 0xb5,  // near PIR threshold
                4 => 0xb6,  // thermopile thresholds
                8 => 0xb8,  // proximity thresholds
                12 => 0xb7, // PIR threshold
                _ => continue,
            };
            let Some(target) = branch(window[3].address, window[3].word, 0x0a) else { continue };
            let sensor = if elf.read(target)? == 0xe1a0_0000 | object {
                branch(target + 4, elf.read(target + 4)?, 0xeb)
            } else {
                inlined_threshold(&elf, &arm, target, object, model, offset, send, message, &imports)?
            };
            let Some(sensor) = sensor else { continue };
            sender(
                &elf,
                &arm,
                sensor,
                send,
                message,
                if message == 0xb6 {
                    17
                } else if message == 0xb8 {
                    13
                } else {
                    11
                },
            )?;
            thresholds.push(Threshold { enabled_field: field, message, sender: sensor });
        }
        thresholds.sort_by_key(|s| s.enabled_field);
        require(
            thresholds.iter().map(|s| s.enabled_field).collect::<Vec<_>>() == [0, 4, 8, 12],
            "detached sleep lacks the four verified presence thresholds",
        )?;
        applications.push((start, offset, store & 4095, thresholds));
    }
    let (_apply, model, quiet_field, thresholds) = unique(applications, "native sensor sleep application")?;

    // Find the normal event's fixed-size setter by its exact ABI, then trace
    // its enqueue caller back to sleep preparation. No firmware address is
    // assumed, and generic safety-setting methods cannot satisfy this chain.
    let mut setters = BTreeSet::new();
    for (_, start) in callers(&elf, &arm, memcpy)? {
        let Ok(code) = arm.body(start) else { continue };
        if code.len() == 5
            && code[0].word == 0xe3a0_2000 | arm_immediate(CONFIG_SIZE)?
            && code[1].word == 0xe92d_4010
            && code[2].word == 0xe280_0008
            && branch(code[3].address, code[3].word, 0xeb) == Some(memcpy)
            && code[4].word == 0xe8bd_8010
        {
            setters.insert(start);
        }
    }
    let setter = unique(setters, "744-byte native sleep event setter")?;
    let queues: BTreeSet<_> = callers(&elf, &arm, setter)?.into_iter().map(|(_, start)| start).collect();
    let queue = unique(queues, "native sleep configuration enqueue")?;
    let queue_code = arm.full_code(queue)?;
    require(
        queue_code.iter().any(|i| i.word == 0xe3a0_0e2f) // sizeof(event): 752
            && queue_code.iter().any(|i| i.word & 0xfff0_ffff == 0xe350_0001),
        "unrecognized native sleep enqueue",
    )?;
    let mut preparations = Vec::new();
    for (enqueue, prepare) in callers(&elf, &arm, queue)? {
        let code = arm.full_code(prepare)?;
        if code.len() < 10 || code[0].word != 0xe92d_4070 || code[1].word & 0xffff_0fff != 0xe1a0_0000 {
            continue;
        }
        let owner = (code[1].word >> 12) & 15;
        let Some((1, cfg_owner, config)) = load(elf.read(enqueue - 8)?) else { continue };
        let Some((0, ctl_owner, controller)) = load(elf.read(enqueue - 4)?) else { continue };
        if cfg_owner != owner || ctl_owner != owner || load(code[2].word) != Some((0, 0, config)) {
            continue;
        }
        let veto = unique(
            code.windows(2)
                .filter_map(|w| (w[0].word == 0xe3a0_0002 && w[1].word == 0xe8bd_8070).then_some(w[0].address)),
            "native sleep veto return",
        )?;
        for window in code.windows(4) {
            if load(window[0].word) != Some((0, owner, controller)) || window[2].word != 0xe350_0000 {
                continue;
            }
            let Some(getter) = branch(window[1].address, window[1].word, 0xeb) else { continue };
            let body = arm.body(getter)?;
            if body.len() != 2 || body[1].word != 0xe12f_ff1e {
                continue;
            }
            let Some((0, 0, attached_field)) = load(body[0].word) else { continue };
            let Some(ready) = branch(window[3].address, window[3].word, 0x0a) else { continue };
            if elf.read(ready)? != 0xe3a0_0000 || elf.read(ready + 4)? != 0xe8bd_8070 {
                continue;
            }
            preparations.push(Sites {
                gate: window[3].address,
                prepare,
                wake_mask,
                quiet,
                thresholds: thresholds.clone(),
                original: window[3].word,
                owner,
                controller,
                config,
                model,
                quiet_field,
                attached_field,
                communicator,
                serial_fd,
                ready,
                veto,
                memcpy,
            });
        }
    }
    unique(preparations, "detached native sleep preparation guard")
}

fn arm_immediate(value: u32) -> Result<u32> {
    for rotation in 0..16 {
        let byte = value.rotate_left(rotation * 2);
        if byte <= 255 {
            return Ok(rotation << 8 | byte);
        }
    }
    device("detached sleep: unencodable ARM immediate")
}

pub(super) fn append(stock: &[u8], sites: &Sites, address: u32) -> Result<(Vec<u8>, Vec<(u32, u32)>)> {
    let elf = Elf::parse(stock)?;
    require(elf.read(sites.gate)? == sites.original, "native sleep guard changed")?;
    let mut code = vec![
        encoded_branch(address, sites.gate + 4, 0x1a00_0000)?,
        0xe92d_41f0, // push {r4-r8,lr}, retaining eight-byte alignment
        0xe1a0_7000 | sites.owner,
        0xe597_4000 | sites.controller,
        0xe597_5000 | sites.config,
        0xe594_3000 | sites.quiet_field,
        0xe353_0001,
        0,
    ];
    let mut missing_fd = Vec::new();
    code.extend([0xe594_3000 | sites.communicator, 0xe353_0000]);
    missing_fd.push(code.len());
    code.push(0);
    code.extend([0xe593_3000 | sites.serial_fd, 0xe353_0000]);
    missing_fd.push(code.len());
    code.push(0);
    code.extend([
        0xe284_6000 | arm_immediate(sites.model)?,
        0xe1a0_0006,
        0xe1a0_1005,
        0xe3a0_2000 | arm_immediate(CONFIG_SIZE)?,
    ]);
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.memcpy, 0xeb00_0000)?);
    for sensor in &sites.thresholds {
        code.extend([0xe595_3000 | sensor.enabled_field, 0xe353_0001]);
        let skip = code.len();
        code.extend([0, 0xe1a0_0004]);
        code.push(encoded_branch(address + 4 * code.len() as u32, sensor.sender, 0xeb00_0000)?);
        code[skip] = encoded_branch(address + 4 * skip as u32, address + 4 * code.len() as u32, 0x1a00_0000)?;
    }
    code.push(0xe1a0_0004);
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.wake_mask, 0xeb00_0000)?);
    code.push(0xe1a0_0004);
    code.push(encoded_branch(address + 4 * code.len() as u32, sites.quiet, 0xeb00_0000)?);
    code.extend([0xe350_0000, 0x03a0_3001, 0x0584_3000 | sites.quiet_field]);
    let failed = code.len();
    code.push(0);
    let ready = address + 4 * code.len() as u32;
    code.extend([0xe8bd_41f0, encoded_branch(ready + 4, sites.ready, 0xea00_0000)?]);
    let veto = address + 4 * code.len() as u32;
    code.extend([0xe8bd_41f0, encoded_branch(veto + 4, sites.veto, 0xea00_0000)?]);
    code[7] = encoded_branch(address + 28, ready, 0x0a00_0000)?;
    code[failed] = encoded_branch(address + 4 * failed as u32, veto, 0x1a00_0000)?;
    for index in missing_fd {
        code[index] = encoded_branch(address + 4 * index as u32, veto, 0x0a00_0000)?;
    }
    Ok((
        code.into_iter().flat_map(u32::to_le_bytes).collect(),
        vec![(sites.gate, encoded_branch(sites.gate, address, 0xea00_0000)?)],
    ))
}
