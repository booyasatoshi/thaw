//! Allowlisted startup-artwork evidence, separate from what was displayed.
//! Raw native configuration and the rest of the kernel command line never
//! leave these readers. No boot settings, services or files are changed.

use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PNG_BYTES: usize = 2 * 1024 * 1024;
const CONFIG_BYTES: usize = 64 * 1024;
const CMDLINE_BYTES: usize = 16 * 1024;
const RECEIPT_BYTES: usize = 4 * 1024;
const ARTWORK: [(&str, &str, &str, u32, u32); 2] = [
    (
        "splash",
        "nestlabs/share/images/G_splash_88px.png",
        "cc0bd414065495af3eb4dfd09d81c2c3aa6ce04f51d63de467ad56c91480c049",
        188,
        188,
    ),
    (
        "animation",
        "nestlabs/share/images/G_animation_168frames_94px.png",
        "b5c96305ce03d234979a0f66f435b31f9aef811359ecfb73930c7905cce87beb",
        658,
        2256,
    ),
];
const CONFIGS: [&str; 4] = ["nestlabs", "client", "product", "demo"];

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Header evidence only; this does not decode pixels or attest to a successful
/// native render. File length is bounded before allocation by the caller.
fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 33 || &bytes[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn artwork(root: &Path, (id, path, expected, width, height): (&str, &str, &str, u32, u32)) -> Value {
    let mut report = json!({
        "id":id,"path":format!("/{path}"),"source":"installed_png",
        "status":"unknown","exists":null,"sha256":null,"width":null,"height":null,
        "expected_sha256":expected,"expected_width":width,"expected_height":height,
        "matches_release_artwork":null,"header_validation":"ihdr_only",
    });
    match super::configuration::bounded_file(&root.join(path), PNG_BYTES) {
        Ok(bytes) => {
            report["exists"] = true.into();
            if let Some((width, height)) = dimensions(&bytes) {
                let actual = digest(&bytes);
                report["status"] = "checked".into();
                report["sha256"] = actual.clone().into();
                report["width"] = width.into();
                report["height"] = height.into();
                report["matches_release_artwork"] = (actual == expected).into();
            } else {
                report["status"] = "malformed".into();
            }
        }
        Err(status) => {
            report["status"] = status.into();
            if status == "missing" {
                report["exists"] = false.into();
            }
        }
    }
    report
}

fn kernel_logo(root: &Path) -> Value {
    let read = || -> Result<bool, &'static str> {
        let bytes = super::configuration::bounded_file(&root.join("proc/cmdline"), CMDLINE_BYTES)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "malformed")?;
        Ok(text.split_ascii_whitespace().any(|argument| argument == "logo.nologo"))
    };
    match read() {
        Ok(suppressed) => json!({"source":"kernel_cmdline","status":"checked","logo_nologo":suppressed}),
        Err(status) => json!({"source":"kernel_cmdline","status":status,"logo_nologo":null}),
    }
}

fn native_config(root: &Path, name: &str) -> Value {
    let path = format!("etc/nestlabs/{name}.config");
    let read = || -> Result<Option<bool>, &'static str> {
        let bytes = super::configuration::bounded_file(&root.join(&path), CONFIG_BYTES)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "malformed")?;
        let document = roxmltree::Document::parse_with_options(
            text,
            roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 16_384, ..Default::default() },
        )
        .map_err(|_| "malformed")?;
        let config = document.root_element();
        if !config.has_tag_name("config") {
            return Err("malformed");
        }
        let mut settings = config
            .children()
            .filter(|node| node.has_tag_name("a") && node.attribute("key") == Some("skipbootanimation"));
        let Some(setting) = settings.next() else { return Ok(None) };
        if settings.next().is_some() {
            return Err("malformed");
        }
        // The inspected native builds skip only for the exact string "1".
        // No raw value is returned, including unrecognized non-boolean text.
        Ok(Some(setting.attribute("value").ok_or("malformed")? == "1"))
    };
    let (status, configured) = match read() {
        Ok(value) => ("checked", value),
        Err(status) => (status, None),
    };
    json!({"path":format!("/{path}"),"status":status,"skipbootanimation_configured":configured})
}

fn renderer(root: &Path) -> Value {
    let mut report = json!({
        "source":"startup_renderer_status","read_status":"unknown","renderer_status":null,
        "reason":"unknown","image_sha256":null,"width":null,"height":null,"hold_ms":null,
        "matches_release_artwork":null,"scope":"framebuffer_submission",
    });
    let read = || -> Result<Value, &'static str> {
        let bytes =
            super::configuration::bounded_file(&root.join("var/run/unfr0zen/boot-splash.status"), RECEIPT_BYTES)?;
        serde_json::from_slice(&bytes).map_err(|_| "malformed")
    };
    match read() {
        Ok(value) => {
            let Some(status @ ("displayed" | "skipped" | "failed")) = value["status"].as_str() else {
                report["read_status"] = "malformed".into();
                return report;
            };
            report["read_status"] = "checked".into();
            report["renderer_status"] = status.into();
            if let Some(
                reason @ ("unsupported_device"
                | "native_running"
                | "already_shown"
                | "unsupported_framebuffer"
                | "framebuffer_io"
                | "artwork_invalid"
                | "unblank_failed"
                | "displayed"
                | "finished"),
            ) = value["reason"].as_str()
            {
                report["reason"] = reason.into();
            }
            if let Some(hash) = value["image_sha256"].as_str().filter(|hash| {
                hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }) {
                report["image_sha256"] = hash.into();
                report["matches_release_artwork"] = (hash == ARTWORK[0].2).into();
            }
            for (name, maximum) in [("width", 4096), ("height", 4096), ("hold_ms", 10_000)] {
                if let Some(number) = value[name].as_u64().filter(|number| *number <= maximum) {
                    report[name] = number.into();
                }
            }
        }
        Err(status) => report["read_status"] = status.into(),
    }
    report
}

fn collect_at(root: &Path) -> Value {
    json!({
        "schema":1,"sampling":"once_per_monitor","sampled_at":super::timestamp(std::time::SystemTime::now()),
        "artwork":ARTWORK.into_iter().map(|entry|artwork(root,entry)).collect::<Vec<_>>(),
        "kernel_logo":kernel_logo(root),
        "native_animation":{
            "source":"allowlisted_native_config_files",
            "files":CONFIGS.into_iter().map(|name|native_config(root,name)).collect::<Vec<_>>(),
            "effective":"not_measured","effective_reason":"running_native_config_not_observed",
        },
        "renderer":renderer(root),
        "displayed_artwork":"not_measured",
    })
}

pub(super) fn collect() -> Value {
    collect_at(Path::new("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, name: &str, bytes: &[u8]) {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn release_pngs_match_the_expected_artwork_contract() {
        let root = tempfile::tempdir().unwrap();
        let assets: [&[u8]; 2] = [
            include_bytes!(concat!(env!("UNFR0ZEN_ROOT"), "/assets/boot/boot-splash.png")),
            include_bytes!(concat!(env!("UNFR0ZEN_ROOT"), "/assets/boot/boot-animation.png")),
        ];
        for (entry, bytes) in ARTWORK.into_iter().zip(assets) {
            put(root.path(), entry.1, bytes);
            let report = artwork(root.path(), entry);
            assert_eq!(report["status"], "checked");
            assert_eq!(report["exists"], true);
            assert_eq!(report["matches_release_artwork"], true);
            assert_eq!(report["width"], entry.3);
            assert_eq!(report["height"], entry.4);
        }
    }

    #[test]
    fn missing_malformed_oversized_and_different_artwork_remain_distinct() {
        let root = tempfile::tempdir().unwrap();
        let entry = ARTWORK[0];
        assert_eq!(artwork(root.path(), entry)["exists"], false);
        put(root.path(), entry.1, b"not png: must-not-be-published");
        let malformed = artwork(root.path(), entry);
        assert_eq!(malformed["status"], "malformed");
        assert_eq!(malformed["sha256"], Value::Null);
        put(root.path(), entry.1, &vec![0; PNG_BYTES + 1]);
        assert_eq!(artwork(root.path(), entry)["status"], "too_large");
        let mut different = include_bytes!(concat!(env!("UNFR0ZEN_ROOT"), "/assets/boot/boot-splash.png")).to_vec();
        different.push(0);
        put(root.path(), entry.1, &different);
        assert_eq!(artwork(root.path(), entry)["matches_release_artwork"], false);
    }

    #[test]
    fn only_the_exact_kernel_logo_flag_leaves_the_command_line() {
        let root = tempfile::tempdir().unwrap();
        put(root.path(), "proc/cmdline", b"secret=must-not-be-published other=logo.nologo logo.nologo_extra\n");
        assert_eq!(kernel_logo(root.path())["logo_nologo"], false);
        put(root.path(), "proc/cmdline", b"secret=must-not-be-published logo.nologo root=private\n");
        let report = kernel_logo(root.path());
        assert_eq!(report["logo_nologo"], true);
        assert!(!report.to_string().contains("must-not-be-published"));
        assert!(!report.to_string().contains("root=private"));
    }

    #[test]
    fn native_config_is_qualified_and_never_publishes_other_settings() {
        let root = tempfile::tempdir().unwrap();
        for (value, expected) in [("1", true), ("0", false), ("true", false)] {
            put(
                root.path(),
                "etc/nestlabs/client.config",
                format!("<config><a key='skipbootanimation' value='{value}'/><a key='secret' value='must-not-be-published'/></config>").as_bytes(),
            );
            let report = collect_at(root.path());
            assert_eq!(report["native_animation"]["files"][1]["skipbootanimation_configured"], expected);
            assert_eq!(report["native_animation"]["effective"], "not_measured");
            assert!(!report.to_string().contains("must-not-be-published"));
        }
        put(
            root.path(),
            "etc/nestlabs/client.config",
            b"<config><a key='skipbootanimation' value='1'/><a key='skipbootanimation' value='0'/></config>",
        );
        assert_eq!(native_config(root.path(), "client")["status"], "malformed");
        put(root.path(), "etc/nestlabs/client.config", b"<config/>");
        assert_eq!(native_config(root.path(), "client")["skipbootanimation_configured"], Value::Null);
    }

    #[test]
    fn renderer_receipt_exposes_only_bounded_outcomes_and_no_visibility_claim() {
        let root = tempfile::tempdir().unwrap();
        let path = "var/run/unfr0zen/boot-splash.status";
        let receipt = json!({
            "status":"displayed","reason":"must-not-be-published","image_sha256":ARTWORK[0].2,
            "width":188,"height":188,"hold_ms":750,"secret":"must-not-be-published",
        });
        put(root.path(), path, receipt.to_string().as_bytes());
        let report = renderer(root.path());
        assert_eq!(report["renderer_status"], "displayed");
        assert_eq!(report["matches_release_artwork"], true);
        assert_eq!(report["scope"], "framebuffer_submission");
        assert!(!report.to_string().contains("must-not-be-published"));
        put(root.path(), path, br#"{"status":"displayed","image_sha256":"secret","width":999999,"hold_ms":999999}"#);
        let report = renderer(root.path());
        assert_eq!(report["image_sha256"], Value::Null);
        assert_eq!(report["width"], Value::Null);
        assert_eq!(report["hold_ms"], Value::Null);
        put(root.path(), path, br#"{"status":"must-not-be-published"}"#);
        assert_eq!(renderer(root.path())["read_status"], "malformed");
        put(root.path(), path, &vec![0; RECEIPT_BYTES + 1]);
        assert_eq!(renderer(root.path())["read_status"], "too_large");
    }
}
