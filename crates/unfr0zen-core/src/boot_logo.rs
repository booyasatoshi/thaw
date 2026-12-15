//! Narrow, validated changes to the gen 3's existing kernel command lines.
//! The signed kernel, boot selection and every unrelated variable stay intact.

use std::collections::BTreeMap;

use crate::{device, Result};

pub const ENV_SIZE: usize = 65536;
pub const SCRIPTS: [&str; 2] = ["nandboot0", "nandboot1"];
pub type Values = BTreeMap<String, String>;

fn pair(text: &str, values: &mut Values) -> Result<()> {
    let Some((name, value)) = text.split_once('=') else { return device("malformed boot environment entry") };
    if name.is_empty()
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_#.-".contains(&b))
        || value.contains(['\r', '\n', '\0'])
        || values.insert(name.to_string(), value.to_string()).is_some()
    {
        return device("invalid or duplicate boot environment entry");
    }
    Ok(())
}

pub fn parse_printenv(bytes: &[u8]) -> Result<Values> {
    let text = std::str::from_utf8(bytes).map_err(|_| crate::Error::Device("non-text boot environment".into()))?;
    let mut values = Values::new();
    for line in text.lines() {
        pair(line, &mut values)?;
    }
    if values.is_empty() {
        return device("empty boot environment");
    }
    Ok(values)
}

pub fn parse_raw(bytes: &[u8]) -> Result<(u8, Values)> {
    if bytes.len() != ENV_SIZE || crc32fast::hash(&bytes[5..]) != u32::from_le_bytes(bytes[..4].try_into().unwrap()) {
        return device("boot environment geometry or CRC mismatch");
    }
    let body = &bytes[5..];
    let end = body
        .windows(2)
        .position(|part| part == [0, 0])
        .ok_or_else(|| crate::Error::Device("unterminated boot environment".into()))?;
    let mut values = Values::new();
    for line in body[..end].split(|b| *b == 0) {
        pair(
            std::str::from_utf8(line).map_err(|_| crate::Error::Device("non-text boot environment".into()))?,
            &mut values,
        )?;
    }
    Ok((bytes[4], values))
}

/// Both redundant records must be sound. The board's native tool remains the
/// authority for selection: Nest's UBI environment tools need not use upstream
/// raw-NAND or NOR flag rules. Its complete result must match a checked record.
pub fn verify_raw(raw: [&[u8]; 2], effective: &Values) -> Result<()> {
    let [(a, first), (b, second)] = [parse_raw(raw[0])?, parse_raw(raw[1])?];
    if a == b && first != second {
        return device("ambiguous redundant boot environment");
    }
    if effective != &first && effective != &second {
        return device("native boot environment does not match the CRC-validated record");
    }
    Ok(())
}

fn suppress(script: &str, slot: usize) -> Result<String> {
    let prefix =
        format!("ubifsmount ubi0:root{slot} && ubifsload ${{fit_addr}} /boot/kernel_fdt.itb && setenv bootargs ");
    let Some(rest) = script.strip_prefix(&prefix) else { return device("unsupported normal boot script") };
    let Some((arguments, tail)) = rest.split_once(" && ") else {
        return device("normal boot script has no boot command");
    };
    if !matches!(tail, "bootm ${fit_addr}#${nlmodel}" | "run final_bootm_command")
        || arguments.is_empty()
        || !arguments.bytes().all(|b| b.is_ascii_alphanumeric() || b" _.,:=/#@+${}-".contains(&b))
        || !arguments.split_whitespace().any(|word| word == format!("root=ubi0:root{slot}"))
        || arguments.split_whitespace().filter(|word| word.starts_with("root=")).count() != 1
    {
        return device("unsupported normal boot arguments");
    }
    // Shell variable expansions are accepted only in their ordinary ${name}
    // form; this never evaluates or executes any part of the boot script.
    let mut remaining = arguments;
    while let Some((_, after)) = remaining.split_once('$') {
        let Some(after) = after.strip_prefix('{') else { return device("unsupported boot argument expansion") };
        let Some((name, rest)) = after.split_once('}') else { return device("unterminated boot argument expansion") };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return device("unsupported boot argument expansion");
        }
        remaining = rest;
    }
    let logos: Vec<_> = arguments.split_whitespace().filter(|word| word.starts_with("logo.nologo")).collect();
    match logos.as_slice() {
        [] => Ok(format!("{prefix}{arguments} logo.nologo && {tail}")),
        ["logo.nologo"] => Ok(script.to_string()),
        _ => device("conflicting kernel logo arguments"),
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub before: Values,
    pub after: Values,
    pub script: Vec<u8>,
}

impl Plan {
    pub fn new(before: Values) -> Result<Self> {
        if !before.get("nlmodel").is_some_and(|value| value.starts_with("Display-3."))
            || !before.get("serial#").is_some_and(|value| {
                (8..=64).contains(&value.len())
                    && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            })
        {
            return device("boot environment is not an identified generation 3 thermostat");
        }
        crate::common::recovery::boot_order(&before)?;
        let mut after = before.clone();
        let mut script = String::new();
        for (slot, name) in SCRIPTS.iter().enumerate() {
            let value = suppress(
                before.get(*name).ok_or_else(|| crate::Error::Device("missing normal boot script".into()))?,
                slot,
            )?;
            let line = format!("{name} {value}\n");
            // The native 2012.10 script parser has a 1024-byte fgets buffer.
            if line.len() >= 1024 {
                return device("normal boot script exceeds the native environment tool's line limit");
            }
            script.push_str(&line);
            after.insert((*name).to_string(), value);
        }
        let used = after.iter().try_fold(1usize, |used, (name, value)| used.checked_add(name.len() + value.len() + 2));
        if used.is_none_or(|used| used > ENV_SIZE - 5) {
            return device("boot environment has no room for kernel logo arguments");
        }
        Ok(Self { before, after, script: script.into_bytes() })
    }

    pub fn changes(&self) -> bool {
        self.before != self.after
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub values: Values,
    pub kernel_sha256: String,
}

/// The local adapter supplies only validated reads and one native batch write.
pub trait Access {
    fn snapshot(&mut self) -> Result<Snapshot>;
    fn write_scripts(&mut self, script: &[u8]) -> Result<()>;
}

pub struct Migration {
    pub plan: Plan,
    kernel_sha256: String,
}

impl Migration {
    pub fn prepare(access: &mut impl Access) -> Result<Self> {
        let snapshot = access.snapshot()?;
        if snapshot.kernel_sha256.len() != 64 || !snapshot.kernel_sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return device("invalid kernel digest during boot-logo preparation");
        }
        Ok(Self { plan: Plan::new(snapshot.values)?, kernel_sha256: snapshot.kernel_sha256 })
    }

    /// Called only after setup's root-file readback has succeeded. A second
    /// read catches concurrent changes before writing; no automatic retry is
    /// safe after an unconfirmed native batch operation.
    pub fn apply(&self, access: &mut impl Access, dry_run: bool) -> Result<bool> {
        self.apply_verified_setup(access, dry_run, &[])
    }

    /// Setup can restore a recognized legacy recoloring to its saved stock
    /// kernel. Accept that exact old/new digest pair only from the successful
    /// setup's flash-readback receipt, without rebasing on an arbitrary current
    /// kernel. The boot overlay itself cannot write the kernel path.
    pub fn apply_verified_setup(
        &self,
        access: &mut impl Access,
        dry_run: bool,
        changes: &[crate::setup::Change],
    ) -> Result<bool> {
        if dry_run {
            return Ok(false);
        }
        let mut kernels = changes.iter().filter(|change| change.name == "boot/kernel_fdt.itb");
        let expected_kernel = if let Some(restore) = kernels.next() {
            if kernels.next().is_some()
                || restore.action != "write"
                || restore.old.as_deref() != Some(self.kernel_sha256.as_str())
            {
                return device("kernel restoration receipt does not match boot-logo preparation");
            }
            restore
                .new
                .as_deref()
                .filter(|sha| sha.len() == 64 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .ok_or_else(|| crate::Error::Device("kernel restoration receipt has no valid new digest".into()))?
        } else {
            &self.kernel_sha256
        };
        let current = access.snapshot()?;
        if current.values != self.plan.before || current.kernel_sha256 != expected_kernel {
            return device("boot environment or kernel changed after preparation; kernel logo was not changed");
        }
        if !self.plan.changes() {
            return Ok(false);
        }
        if access.write_scripts(&self.plan.script).is_err() {
            return device("kernel logo environment write was not confirmed; inspect the environment before retrying");
        }
        let current = access.snapshot()?;
        if current.values != self.plan.after || current.kernel_sha256 != expected_kernel {
            return device(
                "kernel logo environment readback or unchanged-kernel verification failed; do not retry automatically",
            );
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> Values {
        Values::from([
            ("nlmodel".into(), "Display-3.4".into()),
            ("serial#".into(), "FIXTURE000000001".into()),
            ("bootcmd".into(), "run nandboot0 || run nandboot1 || reset".into()),
            ("ethaddr".into(), "02:00:00:00:00:01".into()),
            ("nandboot0".into(), normal(0)),
            ("nandboot1".into(), normal(1)),
        ])
    }

    fn normal(slot: usize) -> String {
        format!("ubifsmount ubi0:root{slot} && ubifsload ${{fit_addr}} /boot/kernel_fdt.itb && setenv bootargs console=${{console}},${{baudrate}} root=ubi0:root{slot} rootfstype=ubifs rootwait && bootm ${{fit_addr}}#${{nlmodel}}")
    }

    fn raw(generation: u8, values: &Values) -> Vec<u8> {
        let mut raw = vec![0; ENV_SIZE];
        raw[4] = generation;
        let mut at = 5;
        for (name, value) in values {
            let line = format!("{name}={value}\0");
            raw[at..at + line.len()].copy_from_slice(line.as_bytes());
            at += line.len();
        }
        let crc = crc32fast::hash(&raw[5..]);
        raw[..4].copy_from_slice(&crc.to_le_bytes());
        raw
    }

    #[test]
    fn validates_redundant_crc_native_selection_and_rollover() {
        let values = values();
        let mut older = values.clone();
        older.insert("unrelated".into(), "older".into());
        assert!(verify_raw([&raw(255, &older), &raw(0, &values)], &values).is_ok());
        assert!(verify_raw([&raw(4, &older), &raw(5, &values)], &values).is_ok());
        assert!(verify_raw([&raw(0, &older), &raw(128, &values)], &values).is_ok());
        assert!(verify_raw([&raw(0, &older), &raw(0, &values)], &values).is_err());
        let mut foreign = values.clone();
        foreign.insert("unexpected".into(), "changed".into());
        assert!(verify_raw([&raw(4, &older), &raw(5, &values)], &foreign).is_err());
        let mut broken = raw(0, &values);
        broken[100] ^= 1;
        assert!(verify_raw([&broken, &raw(1, &values)], &values).is_err());
    }

    #[test]
    fn rejects_duplicate_or_non_text_environment_records() {
        assert!(parse_printenv(b"a=1\na=2\n").is_err());
        assert!(parse_printenv(b"a=\xff\n").is_err());
        let mut data = raw(0, &Values::from([("a".into(), "1".into())]));
        data[9..13].copy_from_slice(b"a=2\0");
        let crc = crc32fast::hash(&data[5..]);
        data[..4].copy_from_slice(&crc.to_le_bytes());
        assert!(parse_raw(&data).is_err());
    }

    #[test]
    fn changes_only_the_two_normal_scripts_and_is_idempotent() {
        let original = values();
        let plan = Plan::new(original.clone()).unwrap();
        for (name, value) in &plan.after {
            if SCRIPTS.contains(&name.as_str()) {
                assert_eq!(value, &original[name].replace(" && bootm", " logo.nologo && bootm"));
            } else {
                assert_eq!(value, &original[name]);
            }
        }
        assert!(plan.changes());
        assert!(!Plan::new(plan.after).unwrap().changes());
    }

    #[test]
    fn refuses_unknown_syntax_conflicts_lengths_and_full_environments() {
        for invalid in [
            normal(1),
            normal(0).replace("rootwait", "rootwait; reboot"),
            normal(0).replace("rootwait", "$(reboot)"),
            normal(0).replace("rootwait", "logo.nologo=0"),
            normal(0).replace("rootwait", "logo.nologo logo.nologo"),
            normal(0).replace("rootwait", &"x".repeat(1024)),
        ] {
            let mut values = values();
            values.insert("nandboot0".into(), invalid);
            assert!(Plan::new(values).is_err());
        }
        let mut full = values();
        full.insert("unrelated".into(), "x".repeat(ENV_SIZE));
        assert!(Plan::new(full).is_err());
    }

    struct Fake {
        current: Snapshot,
        writes: usize,
        corrupt_after: bool,
        fail_write: bool,
    }

    impl Access for Fake {
        fn snapshot(&mut self) -> Result<Snapshot> {
            Ok(self.current.clone())
        }
        fn write_scripts(&mut self, _: &[u8]) -> Result<()> {
            self.writes += 1;
            self.current.values = Plan::new(self.current.values.clone())?.after;
            if self.corrupt_after {
                self.current.kernel_sha256 = "b".repeat(64);
            }
            if self.fail_write {
                return device("write failed");
            }
            Ok(())
        }
    }

    fn fake() -> Fake {
        Fake {
            current: Snapshot { values: values(), kernel_sha256: "a".repeat(64) },
            writes: 0,
            corrupt_after: false,
            fail_write: false,
        }
    }

    #[test]
    fn preflight_never_writes_and_a_verified_apply_writes_once() {
        let mut access = fake();
        let migration = Migration::prepare(&mut access).unwrap();
        assert_eq!(access.writes, 0);
        assert!(!migration.apply(&mut access, true).unwrap());
        assert_eq!(access.writes, 0);
        assert!(migration.apply(&mut access, false).unwrap());
        assert_eq!(access.writes, 1);
        let migration = Migration::prepare(&mut access).unwrap();
        assert!(!migration.apply(&mut access, false).unwrap());
        assert_eq!(access.writes, 1);
    }

    #[test]
    fn refuses_changed_preflight_and_reports_unconfirmed_or_corrupt_writes() {
        let mut access = fake();
        let migration = Migration::prepare(&mut access).unwrap();
        access.current.values.insert("unrelated".into(), "changed".into());
        assert!(migration.apply(&mut access, false).is_err());
        assert_eq!(access.writes, 0);
        for (corrupt_after, fail_write) in [(true, false), (false, true)] {
            let mut access = fake();
            let migration = Migration::prepare(&mut access).unwrap();
            access.corrupt_after = corrupt_after;
            access.fail_write = fail_write;
            assert!(migration.apply(&mut access, false).is_err());
            assert_eq!(access.writes, 1);
        }
    }

    fn kernel_restore() -> crate::setup::Change {
        crate::setup::Change {
            name: "boot/kernel_fdt.itb".into(),
            action: "write",
            old: Some("a".repeat(64)),
            new: Some("c".repeat(64)),
        }
    }

    #[test]
    fn verified_legacy_kernel_restore_allows_only_its_reported_new_digest() {
        let mut access = fake();
        let migration = Migration::prepare(&mut access).unwrap();
        access.current.kernel_sha256 = "c".repeat(64);
        // The ordinary API retains its strict unchanged-kernel contract.
        assert!(migration.apply(&mut access, false).is_err());
        assert_eq!(access.writes, 0);
        assert!(!migration.apply_verified_setup(&mut access, true, &[kernel_restore()]).unwrap());
        assert_eq!(access.writes, 0);
        assert!(migration.apply_verified_setup(&mut access, false, &[kernel_restore()]).unwrap());
        assert_eq!(access.writes, 1);
        assert_eq!(access.current.kernel_sha256, "c".repeat(64));
        assert_eq!(access.current.values, migration.plan.after);
    }

    #[test]
    fn unreported_or_mismatched_kernel_restorations_never_write_the_environment() {
        let receipt = kernel_restore();
        let mut wrong_path = receipt.clone();
        wrong_path.name = "boot/kernel_fdt.itb.original".into();
        let mut wrong_action = receipt.clone();
        wrong_action.action = "create";
        let mut wrong_old = receipt.clone();
        wrong_old.old = Some("b".repeat(64));
        let mut missing_old = receipt.clone();
        missing_old.old = None;
        let mut wrong_new = receipt.clone();
        wrong_new.new = Some("b".repeat(64));
        let mut missing_new = receipt.clone();
        missing_new.new = None;
        let mut malformed_new = receipt.clone();
        malformed_new.new = Some("not-a-digest".into());
        let mut non_hex_new = receipt.clone();
        non_hex_new.new = Some("g".repeat(64));
        for changes in [
            vec![],
            vec![wrong_path],
            vec![wrong_action],
            vec![wrong_old],
            vec![missing_old],
            vec![wrong_new],
            vec![missing_new],
            vec![malformed_new],
            vec![non_hex_new],
            vec![receipt.clone(), receipt],
        ] {
            let mut access = fake();
            let migration = Migration::prepare(&mut access).unwrap();
            access.current.kernel_sha256 = "c".repeat(64);
            assert!(migration.apply_verified_setup(&mut access, false, &changes).is_err());
            assert_eq!(access.writes, 0);
        }
    }

    #[test]
    fn verified_kernel_restore_preserves_environment_and_kernel_concurrency_guards() {
        let mut access = fake();
        let migration = Migration::prepare(&mut access).unwrap();
        access.current.kernel_sha256 = "c".repeat(64);
        access.current.values.insert("unrelated".into(), "changed".into());
        assert!(migration.apply_verified_setup(&mut access, false, &[kernel_restore()]).is_err());
        assert_eq!(access.writes, 0);

        let mut access = fake();
        let migration = Migration::prepare(&mut access).unwrap();
        access.current.kernel_sha256 = "c".repeat(64);
        access.corrupt_after = true;
        assert!(migration.apply_verified_setup(&mut access, false, &[kernel_restore()]).is_err());
        assert_eq!(access.writes, 1);
    }

    #[test]
    fn unrelated_verified_setup_writes_do_not_relax_the_kernel_requirement() {
        let mut unrelated = kernel_restore();
        unrelated.name = "nestlabs/sbin/nlclient".into();
        let mut access = fake();
        let migration = Migration::prepare(&mut access).unwrap();
        assert!(migration.apply_verified_setup(&mut access, false, &[unrelated]).unwrap());
        assert_eq!(access.current.kernel_sha256, "a".repeat(64));
        assert_eq!(access.writes, 1);
    }

    #[test]
    fn archived_environment_fixtures_when_provided() {
        let Some(directory) = std::env::var_os("THAW_BOOT_ENV_FIXTURES") else { return };
        let mut checked = 0;
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if !path.join("before.json").is_file() || !path.join("env0.bin").is_file() {
                continue;
            }
            let saved: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path.join("before.json")).unwrap()).unwrap();
            let effective: Values = serde_json::from_value(saved["environment"].clone()).unwrap();
            let raw = [std::fs::read(path.join("env0.bin")).unwrap(), std::fs::read(path.join("env1.bin")).unwrap()];
            verify_raw([&raw[0], &raw[1]], &effective).unwrap();
            let plan = Plan::new(effective).unwrap();
            assert!(!Plan::new(plan.after).unwrap().changes());
            checked += 1;
        }
        assert!(checked >= 2, "provide at least two complete private environment fixtures");
    }
}
