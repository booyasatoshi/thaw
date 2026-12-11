//! Bounded, passive socket observations. A socket peer is neither a traffic
//! measurement nor evidence of who initiated a connection.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use serde::Serialize;
use serde_json::{json, Value};

const CONNECTION_LIMIT: usize = 64;
const LISTENER_LIMIT: usize = 32;
const TABLE_BYTES: usize = 256 * 1024;
const TABLE_ROWS: usize = 2048;
const PROCESS_LIMIT: usize = 128;
const PROCESS_ENTRIES: usize = 1024;
const FD_LIMIT: usize = 2048;
const PROCESS_FDS: usize = 128;

#[derive(Clone, Copy)]
struct Limits {
    connections: usize,
    listeners: usize,
    table_bytes: usize,
    table_rows: usize,
    processes: usize,
    process_entries: usize,
    fds: usize,
    process_fds: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: CONNECTION_LIMIT,
            listeners: LISTENER_LIMIT,
            table_bytes: TABLE_BYTES,
            table_rows: TABLE_ROWS,
            processes: PROCESS_LIMIT,
            process_entries: PROCESS_ENTRIES,
            fds: FD_LIMIT,
            process_fds: PROCESS_FDS,
        }
    }
}

#[derive(Default, Serialize)]
struct TableCoverage {
    status: &'static str,
    rows_scanned: usize,
    rows_retained: usize,
    malformed_rows: usize,
    excluded_non_peer_rows: usize,
    omitted_remote_rows: usize,
    listener_rows_scanned: usize,
    listener_rows_retained: usize,
    omitted_listener_rows: usize,
    listeners_truncated: bool,
    truncated: bool,
    permission_denied: bool,
    unavailable_reason: Option<&'static str>,
}

#[derive(Default, Serialize)]
struct Attribution {
    status: &'static str,
    processes_scanned: usize,
    directory_entries_scanned: usize,
    fd_entries_scanned: usize,
    rows_attributed: usize,
    unreadable_entries: usize,
    truncated: bool,
    permission_denied: bool,
}

struct Connection {
    protocol: &'static str,
    family: &'static str,
    local_address: IpAddr,
    local_port: u16,
    destination: IpAddr,
    port: u16,
    state: u8,
    // Used only to join process descriptors; never serialized.
    inode: u64,
}

fn read_bounded(path: &Path, limit: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit.saturating_add(1) as u64).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    Ok((bytes, truncated))
}

/// procfs prints each address word in the kernel's native byte order. IPv6
/// reverses each four-byte word on little-endian units, not all sixteen bytes.
fn endpoint(text: &str, ipv6: bool) -> Option<(IpAddr, u16)> {
    let (address, port) = text.split_once(':')?;
    if port.len() != 4
        || address.len() != if ipv6 { 32 } else { 8 }
        || !port.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !address.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let port = u16::from_str_radix(port, 16).ok()?;
    let mut bytes = [0; 16];
    for (index, word) in address.as_bytes().chunks_exact(8).enumerate() {
        let word = u32::from_str_radix(std::str::from_utf8(word).ok()?, 16).ok()?;
        bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_ne_bytes());
    }
    let address = if ipv6 {
        IpAddr::V6(Ipv6Addr::from(bytes))
    } else {
        IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))
    };
    Some((address, port))
}

fn parse_row(line: &str, protocol: &'static str, ipv6: bool) -> Option<Connection> {
    let mut fields = line.split_whitespace();
    fields.next()?.strip_suffix(':')?.parse::<usize>().ok()?;
    let (local_address, local_port) = endpoint(fields.next()?, ipv6)?;
    let (destination, port) = endpoint(fields.next()?, ipv6)?;
    let state = fields.next()?;
    if state.len() != 2 || !state.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let state = u8::from_str_radix(state, 16).ok()?;
    let inode = fields.nth(5)?;
    if inode.is_empty() || !inode.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let inode = inode.parse::<u64>().ok()?;
    Some(Connection {
        protocol,
        family: if ipv6 { "ipv6" } else { "ipv4" },
        local_address,
        local_port,
        destination,
        port,
        state,
        inode,
    })
}

fn peer(connection: &Connection) -> bool {
    connection.port != 0 && !connection.destination.is_unspecified() && connection.state != 0x0a
}

fn unavailable(kind: io::ErrorKind) -> TableCoverage {
    TableCoverage {
        status: "unavailable",
        permission_denied: kind == io::ErrorKind::PermissionDenied,
        unavailable_reason: Some(match kind {
            io::ErrorKind::PermissionDenied => "permission_denied",
            io::ErrorKind::NotFound => "not_present",
            _ => "read_error",
        }),
        ..Default::default()
    }
}

fn table(
    path: &Path,
    protocol: &'static str,
    ipv6: bool,
    connections: &mut Vec<Connection>,
    listeners: &mut Vec<Connection>,
    limits: Limits,
) -> TableCoverage {
    let (bytes, truncated) = match read_bounded(path, limits.table_bytes) {
        Ok(read) => read,
        Err(error) => return unavailable(error.kind()),
    };
    let mut coverage =
        TableCoverage { status: "observed_snapshot", truncated, listeners_truncated: truncated, ..Default::default() };
    let mut lines = bytes.split(|byte| *byte == b'\n');
    let header = lines.next().and_then(|line| std::str::from_utf8(line).ok()).unwrap_or_default();
    if !header.contains("local_address") || !(header.contains("rem_address") || header.contains("remote_address")) {
        coverage.malformed_rows += 1;
    }
    for line in lines {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if coverage.rows_scanned >= limits.table_rows {
            coverage.truncated = true;
            coverage.listeners_truncated = true;
            break;
        }
        coverage.rows_scanned += 1;
        let Some(connection) = std::str::from_utf8(line).ok().and_then(|line| parse_row(line, protocol, ipv6)) else {
            coverage.malformed_rows += 1;
            continue;
        };
        if !peer(&connection) {
            coverage.excluded_non_peer_rows += 1;
            if connection.protocol == "tcp" && connection.state == 0x0a {
                coverage.listener_rows_scanned += 1;
                if listeners.len() >= limits.listeners {
                    coverage.omitted_listener_rows += 1;
                    coverage.listeners_truncated = true;
                    coverage.truncated = true;
                } else {
                    coverage.listener_rows_retained += 1;
                    listeners.push(connection);
                }
            }
        } else if connections.len() >= limits.connections {
            coverage.omitted_remote_rows += 1;
            coverage.truncated = true;
        } else {
            coverage.rows_retained += 1;
            connections.push(connection);
        }
    }
    if coverage.truncated || coverage.malformed_rows > 0 {
        coverage.status = "partial";
    }
    coverage
}

fn process_label(comm: &[u8]) -> &'static str {
    match comm.strip_suffix(b"\n").unwrap_or(comm) {
        b"nestlocal" | b"thaw" | b"thread-rcp" => "thaw",
        b"nlclient" | b"nlnetd" | b"nlsleepd" | b"nlbackplate" | b"nlwpantund" | b"nlupdater" => "native",
        b"connmand" => "connmand",
        b"ntpd" => "ntpd",
        _ => "other",
    }
}

fn socket_inode(target: &Path) -> Option<u64> {
    let target = target.to_str()?;
    let inode = target.strip_prefix("socket:[")?.strip_suffix(']')?;
    (!inode.is_empty() && inode.bytes().all(|byte| byte.is_ascii_digit())).then(|| inode.parse().ok()).flatten()
}

fn attribution_error(coverage: &mut Attribution, error: &io::Error) {
    coverage.unreadable_entries += 1;
    coverage.permission_denied |= error.kind() == io::ErrorKind::PermissionDenied;
}

fn attribute(
    root: &Path,
    connections: &[Connection],
    listeners: &[Connection],
    limits: Limits,
) -> (Attribution, BTreeMap<u64, BTreeSet<&'static str>>) {
    let mut owners: BTreeMap<_, BTreeSet<_>> = connections
        .iter()
        .chain(listeners)
        .filter(|row| row.inode != 0)
        .map(|row| (row.inode, BTreeSet::new()))
        .collect();
    let mut coverage = Attribution { status: "not_needed", ..Default::default() };
    if owners.is_empty() {
        return (coverage, owners);
    }
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            coverage.status = "unavailable";
            attribution_error(&mut coverage, &error);
            return (coverage, owners);
        }
    };
    coverage.status = "observed_snapshot";
    for entry in entries {
        if coverage.directory_entries_scanned >= limits.process_entries {
            coverage.truncated = true;
            break;
        }
        coverage.directory_entries_scanned += 1;
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                attribution_error(&mut coverage, &error);
                continue;
            }
        };
        let name = entry.file_name();
        if !name.to_str().is_some_and(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit())) {
            continue;
        }
        if coverage.processes_scanned >= limits.processes {
            coverage.truncated = true;
            break;
        }
        coverage.processes_scanned += 1;
        let (comm, truncated) = match read_bounded(&entry.path().join("comm"), 64) {
            Ok(read) => read,
            Err(error) => {
                attribution_error(&mut coverage, &error);
                continue;
            }
        };
        coverage.truncated |= truncated;
        let label = process_label(&comm);
        let descriptors = match fs::read_dir(entry.path().join("fd")) {
            Ok(descriptors) => descriptors,
            Err(error) => {
                attribution_error(&mut coverage, &error);
                continue;
            }
        };
        for (index, descriptor) in descriptors.enumerate() {
            if index >= limits.process_fds || coverage.fd_entries_scanned >= limits.fds {
                coverage.truncated = true;
                break;
            }
            coverage.fd_entries_scanned += 1;
            let descriptor = match descriptor {
                Ok(descriptor) => descriptor,
                Err(error) => {
                    attribution_error(&mut coverage, &error);
                    continue;
                }
            };
            match fs::read_link(descriptor.path()) {
                Ok(target) => {
                    if let Some(labels) = socket_inode(&target).and_then(|inode| owners.get_mut(&inode)) {
                        labels.insert(label);
                    }
                }
                Err(error) => attribution_error(&mut coverage, &error),
            }
        }
        if coverage.fd_entries_scanned >= limits.fds {
            coverage.truncated = true;
            break;
        }
    }
    coverage.rows_attributed =
        connections.iter().chain(listeners).filter(|row| owners.get(&row.inode).is_some_and(|s| !s.is_empty())).count();
    if coverage.truncated || coverage.unreadable_entries > 0 {
        coverage.status = "partial";
    }
    (coverage, owners)
}

fn destination_scope(address: IpAddr) -> &'static str {
    if let IpAddr::V6(address) = address {
        if let Some(mapped) = address.to_ipv4_mapped() {
            return destination_scope(IpAddr::V4(mapped));
        }
    }
    if address.is_loopback() {
        return "loopback";
    }
    if address.is_multicast() {
        return "multicast";
    }
    match address {
        IpAddr::V4(address) if address.is_link_local() => "link_local",
        IpAddr::V4(address) if address.is_private() => "private",
        IpAddr::V4(address) if address == Ipv4Addr::BROADCAST => "broadcast",
        IpAddr::V6(address) if address.segments()[0] & 0xffc0 == 0xfe80 => "link_local",
        IpAddr::V6(address) if address.segments()[0] & 0xfe00 == 0xfc00 => "private",
        _ => "other",
    }
}

fn state(protocol: &str, code: u8) -> &'static str {
    if protocol == "udp" {
        return match code {
            0x01 => "connected",
            0x07 => "unconnected",
            _ => "unknown",
        };
    }
    match code {
        0x01 => "established",
        0x02 => "syn_sent",
        0x03 => "syn_received",
        0x04 => "fin_wait_1",
        0x05 => "fin_wait_2",
        0x06 => "time_wait",
        0x07 => "closed",
        0x08 => "close_wait",
        0x09 => "last_ack",
        0x0a => "listen",
        0x0b => "closing",
        0x0c => "new_syn_received",
        _ => "unknown",
    }
}

fn collect_from(root: &Path, limits: Limits) -> Value {
    let mut connections = Vec::new();
    let mut listeners = Vec::new();
    let mut tables = BTreeMap::new();
    for (name, protocol, ipv6) in
        [("tcp", "tcp", false), ("tcp6", "tcp", true), ("udp", "udp", false), ("udp6", "udp", true)]
    {
        tables.insert(
            name,
            table(&root.join("net").join(name), protocol, ipv6, &mut connections, &mut listeners, limits),
        );
    }
    let (attribution, owners) = attribute(root, &connections, &listeners, limits);
    let unavailable = tables.values().all(|table| table.status == "unavailable");
    let partial = tables.values().any(|table| table.status != "observed_snapshot")
        || matches!(attribution.status, "partial" | "unavailable");
    let rows: Vec<_> = connections.iter().map(|row| {
        let mut value = json!({
            "protocol":row.protocol,"family":row.family,"destination_ip":row.destination.to_string(),
            "local_address":row.local_address.to_string(),"local_port":row.local_port,
            "destination_port":row.port,"state":state(row.protocol,row.state),"state_code":format!("{:02X}",row.state),
            "destination_scope":destination_scope(row.destination)
        });
        if let Some(labels) = owners.get(&row.inode).filter(|labels| !labels.is_empty()) {
            value["process_labels"] = json!(labels);
        }
        value
    }).collect();
    let listener_rows: Vec<_> = listeners
        .iter()
        .map(|row| {
            let mut value = json!({
                "protocol":row.protocol,"family":row.family,"local_address":row.local_address.to_string(),
                "local_port":row.local_port,"state":"listen","state_code":"0A"
            });
            if let Some(labels) = owners.get(&row.inode).filter(|labels| !labels.is_empty()) {
                value["process_labels"] = json!(labels);
            }
            value
        })
        .collect();
    json!({
        "status":if unavailable {"unavailable"} else if partial {"partial"} else {"observed_snapshot"},
        "source":"linux_proc_net",
        "coverage":{
            "network_namespace":"current","tables":tables,"connection_limit":limits.connections,
            "listener_limit":limits.listeners,
            "table_byte_limit":limits.table_bytes,"table_row_scan_limit":limits.table_rows,
            "truncated":tables.values().any(|table|table.truncated)||attribution.truncated,
            "process_attribution":{
                "status":attribution.status,"source":"proc_fd_inode_and_comm_allowlist",
                "process_limit":limits.processes,"directory_entry_limit":limits.process_entries,
                "fd_entry_limit":limits.fds,"per_process_fd_limit":limits.process_fds,
                "processes_scanned":attribution.processes_scanned,"directory_entries_scanned":attribution.directory_entries_scanned,
                "fd_entries_scanned":attribution.fd_entries_scanned,"rows_attributed":attribution.rows_attributed,
                "unreadable_entries":attribution.unreadable_entries,"truncated":attribution.truncated,
                "permission_denied":attribution.permission_denied
            }
        },
        "connections":rows,
        "listeners":listener_rows,
        "limitations":[
            "remote_peer_not_proof_of_outbound_initiation","socket_snapshot_not_packet_or_traffic_measurement",
            "no_traffic_bytes_or_packet_counts","no_firewall_allowed_or_denied_verdicts",
            "no_historical_or_absence_guarantee","does_not_establish_destination_ownership_or_google_contact",
            "unconnected_udp_not_included","listener_not_proof_of_external_reachability",
            "process_attribution_best_effort_non_atomic","process_labels_are_unverified_comm_allowlist_matches",
            "tables_sampled_sequentially_non_atomic",
            "current_network_namespace_only"
        ]
    })
}

/// The caller supplies the sample's wall-clock and uptime timestamps.
pub(super) fn collect() -> Value {
    collect_from(Path::new("/proc"), Limits::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const HEADER: &str = "  sl local_address rem_address st tx_queue rx_queue tr tm->when retrnsmt uid timeout inode\n";

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("net")).unwrap();
        for name in ["tcp", "tcp6", "udp", "udp6"] {
            fs::write(root.path().join("net").join(name), HEADER).unwrap();
        }
        root
    }

    fn row(remote: &str, state: &str, inode: u64) -> String {
        let local = if remote.len() == 37 { "00000000000000000000000000000000:0001" } else { "0100007F:0001" };
        format!("0: {local} {remote} {state} 00000000:00000000 00:00000000 00000000 1000 0 {inode}\n")
    }

    fn write_table(root: &Path, name: &str, rows: &str) {
        fs::write(root.join("net").join(name), format!("{HEADER}{rows}")).unwrap();
    }

    fn process(root: &Path, pid: &str, name: &[u8], inodes: &[u64]) {
        let path = root.join(pid);
        fs::create_dir_all(path.join("fd")).unwrap();
        fs::write(path.join("comm"), name).unwrap();
        for (fd, inode) in inodes.iter().enumerate() {
            symlink(format!("socket:[{inode}]"), path.join("fd").join(fd.to_string())).unwrap();
        }
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn proc_addresses_decode_little_endian_words_and_network_order_ports() {
        assert_eq!(endpoint("0102A8C0:20FB", false), Some(("192.168.2.1".parse().unwrap(), 8443)));
        assert_eq!(endpoint("0100007F:1F90", false), Some(("127.0.0.1".parse().unwrap(), 8080)));
        assert_eq!(
            endpoint("B80D012004030201080706050C0B0A09:01BB", true),
            Some(("2001:db8:102:304:506:708:90a:b0c".parse().unwrap(), 443))
        );
        assert_eq!(endpoint("00000000000000000000000001000000:0035", true), Some(("::1".parse().unwrap(), 53)));
        let mapped = endpoint("0000000000000000FFFF00000100007F:0035", true).unwrap().0;
        assert_eq!(mapped.to_string(), "::ffff:127.0.0.1");
        assert_eq!(destination_scope(mapped), "loopback");
    }

    #[test]
    fn malformed_rows_and_addresses_are_rejected_without_looking_up_names() {
        for address in ["hostname:01BB", "+0000001:01BB", "0100007F:443", "0100007F:+1BB", "zzzzzzzz:01BB"] {
            assert!(endpoint(address, false).is_none(), "{address}");
        }
        for line in [
            "0: 0100007F:0001 0100007F:0035",
            "0: malformed 0100007F:0035 01 0 0 0 0 0 1",
            "0: 0100007F:0001 0100007F:0035 +1 0 0 0 0 0 1",
            "0: 0100007F:0001 0100007F:0035 01 0 0 0 0 0 not_an_inode",
        ] {
            assert!(parse_row(line, "tcp", false).is_none(), "{line}");
        }
        assert_eq!(socket_inode(Path::new("socket:[134]")), Some(134));
        for target in ["socket:[+134]", "socket:[134]suffix", "pipe:[134]", "socket:[]"] {
            assert_eq!(socket_inode(Path::new(target)), None);
        }
    }

    #[test]
    fn snapshots_keep_remote_loopback_peers_and_exclude_listeners_and_unconnected_udp() {
        let root = fixture();
        write_table(root.path(), "tcp", &(row("00000000:0000", "0A", 0) + &row("0100007F:1F90", "01", 0)));
        write_table(root.path(), "udp", &(row("00000000:0000", "07", 0) + &row("0100007F:0035", "01", 0)));
        let report = collect_from(root.path(), Limits::default());
        assert_eq!(report["status"], "observed_snapshot");
        let connections = report["connections"].as_array().unwrap();
        assert_eq!(connections.len(), 2);
        assert!(connections.iter().all(|row| row["destination_scope"] == "loopback"));
        assert_eq!(connections[0]["destination_ip"], "127.0.0.1");
        assert_eq!(connections[0]["destination_port"], 8080);
        assert_eq!(connections[0]["state"], "established");
        assert_eq!(connections[1]["protocol"], "udp");
        assert_eq!(connections[1]["state"], "connected");
        assert!(report["limitations"]
            .as_array()
            .unwrap()
            .contains(&json!("remote_peer_not_proof_of_outbound_initiation")));
    }

    #[test]
    fn attribution_emits_only_fixed_labels_and_omits_process_identifiers() {
        let root = fixture();
        write_table(root.path(), "tcp", &row("0100007F:01BB", "01", 987654321));
        process(root.path(), "412345", b"private-account-and-secret\n", &[987654321]);
        process(root.path(), "412346", b"nlclient\n", &[987654321]);
        let report = collect_from(root.path(), Limits::default());
        assert_eq!(report["connections"][0]["process_labels"], json!(["native", "other"]));
        let wire = report.to_string();
        for private in ["412345", "412346", "987654321", "private-account-and-secret", "socket:["] {
            assert!(!wire.contains(private), "{private}");
        }
        for (name, label) in
            [(b"nestlocal".as_slice(), "thaw"), (b"connmand", "connmand"), (b"ntpd", "ntpd"), (b"arbitrary", "other")]
        {
            assert_eq!(process_label(name), label);
        }
    }

    #[test]
    fn missing_ipv6_and_unreadable_tables_report_incomplete_coverage() {
        let root = fixture();
        fs::remove_file(root.path().join("net/tcp6")).unwrap();
        fs::remove_file(root.path().join("net/udp")).unwrap();
        fs::create_dir(root.path().join("net/udp")).unwrap();
        let report = collect_from(root.path(), Limits::default());
        assert_eq!(report["status"], "partial");
        assert_eq!(report["coverage"]["tables"]["tcp6"]["status"], "unavailable");
        assert_eq!(report["coverage"]["tables"]["tcp6"]["unavailable_reason"], "not_present");
        assert_eq!(report["coverage"]["tables"]["udp"]["unavailable_reason"], "read_error");
        let missing = tempfile::tempdir().unwrap();
        assert_eq!(collect_from(missing.path(), Limits::default())["status"], "unavailable");
        let denied = serde_json::to_value(unavailable(io::ErrorKind::PermissionDenied)).unwrap();
        assert_eq!(denied["permission_denied"], true);
        assert_eq!(denied["unavailable_reason"], "permission_denied");
    }

    #[test]
    fn socket_table_work_and_output_are_bounded_and_truncation_is_reported() {
        let root = fixture();
        let rows = row("0100007F:0035", "01", 0).repeat(4);
        write_table(root.path(), "tcp", &rows);
        let report = collect_from(root.path(), Limits { connections: 2, ..Limits::default() });
        assert_eq!(report["connections"].as_array().unwrap().len(), 2);
        assert_eq!(report["coverage"]["tables"]["tcp"]["omitted_remote_rows"], 2);
        assert_eq!(report["coverage"]["truncated"], true);
        assert_eq!(report["status"], "partial");
        let report = collect_from(root.path(), Limits { table_rows: 1, ..Limits::default() });
        assert_eq!(report["connections"].as_array().unwrap().len(), 1);
        assert_eq!(report["coverage"]["tables"]["tcp"]["rows_scanned"], 1);
        assert_eq!(report["coverage"]["truncated"], true);
        let report = collect_from(root.path(), Limits { table_bytes: HEADER.len() + 10, ..Limits::default() });
        assert_eq!(report["status"], "partial");
        assert_eq!(report["coverage"]["tables"]["tcp"]["truncated"], true);
    }

    #[test]
    fn process_scans_are_bounded_and_unreadable_entries_are_not_complete_attribution() {
        let root = fixture();
        write_table(root.path(), "tcp", &row("0100007F:0035", "01", 198765432));
        process(root.path(), "100", b"nestlocal\n", &[198765432, 198765432]);
        process(root.path(), "101", b"ntpd\n", &[198765432]);
        let report = collect_from(root.path(), Limits { fds: 1, ..Limits::default() });
        assert!(report["coverage"]["process_attribution"]["fd_entries_scanned"].as_u64().unwrap() <= 1);
        assert_eq!(report["coverage"]["process_attribution"]["truncated"], true);
        assert_eq!(report["status"], "partial");
        let report = collect_from(root.path(), Limits { processes: 1, ..Limits::default() });
        assert_eq!(report["coverage"]["process_attribution"]["processes_scanned"], 1);
        assert_eq!(report["coverage"]["process_attribution"]["truncated"], true);
        fs::remove_file(root.path().join("100/comm")).unwrap();
        let report = collect_from(root.path(), Limits::default());
        assert_eq!(report["coverage"]["process_attribution"]["unreadable_entries"], 1);
        assert_eq!(report["coverage"]["process_attribution"]["status"], "partial");
    }

    #[test]
    fn maximum_peer_rows_and_all_fixed_process_labels_fit_a_small_payload() {
        let root = fixture();
        write_table(
            root.path(),
            "tcp6",
            &row("B80D012004030201080706050C0B0A09:FFFF", "FF", 987654321).repeat(CONNECTION_LIMIT),
        );
        for (pid, name) in [
            ("100", "nlclient"),
            ("101", "nestlocal"),
            ("102", "connmand"),
            ("103", "ntpd"),
            ("104", "unrecognized-process"),
        ] {
            process(root.path(), pid, name.as_bytes(), &[987654321]);
        }
        let report = collect_from(root.path(), Limits::default());
        assert_eq!(report["connections"].as_array().unwrap().len(), CONNECTION_LIMIT);
        assert_eq!(report["connections"][0]["process_labels"].as_array().unwrap().len(), 5);
        assert!(report.to_string().len() < 32 * 1024);
    }

    #[test]
    fn malformed_and_non_utf8_table_rows_make_a_partial_snapshot() {
        let root = fixture();
        let mut bytes = HEADER.as_bytes().to_vec();
        bytes.extend_from_slice(b"malformed\n\xff\n");
        fs::write(root.path().join("net/tcp"), bytes).unwrap();
        let report = collect_from(root.path(), Limits::default());
        assert_eq!(report["status"], "partial");
        assert_eq!(report["coverage"]["tables"]["tcp"]["malformed_rows"], 2);
    }
}
