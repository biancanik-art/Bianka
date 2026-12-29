use bianka::tools::Workspace;
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write};
use tempfile::tempdir;

#[test]
fn bounded_raw_disk_read_reports_exact_bytes_and_limits() {
    let t = tempdir().unwrap();
    let bytes: Vec<u8> = (0..=255).cycle().take(1024).collect();
    fs::write(t.path().join("disk.raw"), &bytes).unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let result = w.execute(
        "read_disk",
        &json!({"path":"disk.raw","offset":512,"length":16}),
    );
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["bytes_read"], 16);
    assert_eq!(result["hex"], "000102030405060708090a0b0c0d0e0f");
    assert_eq!(result["coverage_complete"], true);
    assert_eq!(
        w.execute(
            "read_disk",
            &json!({"path":"disk.raw","offset":0,"length":65537})
        )["ok"],
        false
    );
}
const EPOCH: u64 = 116_444_736_000_000_000;
fn put16(b: &mut [u8], o: usize, n: u16) {
    b[o..o + 2].copy_from_slice(&n.to_le_bytes());
}
fn put32(b: &mut [u8], o: usize, n: u32) {
    b[o..o + 4].copy_from_slice(&n.to_le_bytes());
}
fn put64(b: &mut [u8], o: usize, n: u64) {
    b[o..o + 8].copy_from_slice(&n.to_le_bytes());
}
fn mft() -> Vec<u8> {
    let mut b = vec![0; 1024];
    b[..4].copy_from_slice(b"FILE");
    put16(&mut b, 4, 48);
    put16(&mut b, 6, 3);
    put16(&mut b, 16, 7);
    put16(&mut b, 18, 1);
    put16(&mut b, 20, 56);
    put16(&mut b, 22, 1);
    put32(&mut b, 28, 1024);
    put16(&mut b, 48, 0xbbaa);
    put16(&mut b, 510, 0xbbaa);
    put16(&mut b, 1022, 0xbbaa);
    let at = 56;
    put32(&mut b, at, 0x10);
    put32(&mut b, at + 4, 96);
    put32(&mut b, at + 16, 72);
    put16(&mut b, at + 20, 24);
    for i in 0..4 {
        put64(&mut b, at + 24 + 8 * i, EPOCH + (i as u64) * 10_000_000);
    }
    let at = 152;
    put32(&mut b, at, 0x30);
    put32(&mut b, at + 4, 104);
    put16(&mut b, at + 14, 1);
    put32(&mut b, at + 16, 76);
    put16(&mut b, at + 20, 24);
    let d = at + 24;
    put64(&mut b, d, (3u64 << 48) | 5);
    for i in 0..4 {
        put64(&mut b, d + 8 + 8 * i, EPOCH + (i as u64) * 10_000_000);
    }
    b[d + 64] = 5;
    b[d + 65] = 1;
    for (i, c) in "a.txt".encode_utf16().enumerate() {
        put16(&mut b, d + 66 + 2 * i, c);
    }
    put32(&mut b, 256, 0xffff_ffff);
    put32(&mut b, 24, 264);
    b
}
fn usn(version: u16) -> Vec<u8> {
    if version == 4 {
        let mut b = vec![0; 80];
        put32(&mut b, 0, 80);
        put16(&mut b, 4, 4);
        put32(&mut b, 48, 1);
        put16(&mut b, 60, 1);
        put16(&mut b, 62, 16);
        put64(&mut b, 64, 16);
        put64(&mut b, 72, 64);
        return b;
    }
    let shift = if version == 3 { 16 } else { 0 };
    let name_at = 60 + shift;
    let length = 72 + shift;
    let mut b = vec![0; length];
    put32(&mut b, 0, length as u32);
    put16(&mut b, 4, version);
    put64(&mut b, 8, (2u64 << 48) | 19);
    put64(&mut b, 16 + shift / 2, (3u64 << 48) | 5);
    put64(&mut b, 24 + shift, 1234);
    put64(&mut b, 32 + shift, EPOCH + 20_000_000);
    put32(&mut b, 40 + shift, 0x80000100);
    put16(&mut b, 56 + shift, 10);
    put16(&mut b, 58 + shift, name_at as u16);
    for (i, c) in "a.txt".encode_utf16().enumerate() {
        put16(&mut b, name_at + 2 * i, c);
    }
    b
}
#[test]
fn explicit_timestamp_units_and_offsets() {
    let t = tempdir().unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    for (args, expected) in [
        (
            json!({"value":"2026-11-22T19:15:00+02:00"}),
            "2026-11-22T17:15:00Z",
        ),
        (
            json!({"value":EPOCH.to_string(),"format":"filetime"}),
            "1970-01-01T00:00:00Z",
        ),
        (
            json!({"value":"-1","format":"unix_ms"}),
            "1969-12-31T23:59:59.999Z",
        ),
        (
            json!({"value":"Nov 22 19:15:00","format":"syslog","year":2026,"utc_offset":"+02:00"}),
            "2026-11-22T17:15:00Z",
        ),
    ] {
        let r = w.execute("normalize_timestamp", &args);
        assert_eq!(r["timestamp_utc"], expected, "{r}");
    }
    for args in [
        json!({"value":"2026-11-22 19:15:00"}),
        json!({"value":"1700000000"}),
        json!({"value":"Nov 22 19:15:00","format":"syslog"}),
        json!({"value":"0","format":"filetime"}),
    ] {
        assert_eq!(w.execute("normalize_timestamp", &args)["ok"], false);
    }
}
#[test]
fn ntfs_mft_fixup_names_and_malformed_record() {
    let t = tempdir().unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let b = mft();
    fs::write(t.path().join("mft.bin"), &b).unwrap();
    let args = json!({"source":{"path":"mft.bin"}});
    let r = w.execute("parse_mft", &args);
    assert_eq!(r["coverage_complete"], true, "{r}");
    assert_eq!(r["report"]["events_emitted"], 8);
    assert_eq!(r["events"][0]["timestamp_utc"], "1970-01-01T00:00:00Z");
    assert_eq!(
        r["events"][0]["fields"]["file_names"][0]["filename"],
        "a.txt"
    );
    assert_eq!(
        r["events"][0]["fields"]["file_names"][0]["parent_reference"]["entry"],
        5
    );
    let mut broken = b.clone();
    broken[510] = 0;
    fs::write(t.path().join("mft.bin"), broken).unwrap();
    let r = w.execute("parse_mft", &args);
    assert_eq!(r["coverage_complete"], false, "{r}");
    assert_eq!(r["report"]["parse_errors"], 1);
    assert_eq!(r["report"]["events_emitted"], 0);
}
#[test]
fn usn_v2_v3_v4_and_invalid_length() {
    let t = tempdir().unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let mut b = vec![0; 16];
    for v in [2, 3, 4] {
        b.extend(usn(v));
    }
    let path = t.path().join("usn.bin");
    fs::write(&path, &b).unwrap();
    let args = json!({"source":{"path":"usn.bin"}});
    let r = w.execute("parse_usn", &args);
    assert_eq!(r["coverage_complete"], true, "{r}");
    assert_eq!(r["timestamp_coverage_complete"], false);
    assert_eq!(r["report"]["zero_padding_bytes"], 16);
    assert_eq!(r["report"]["events_emitted"], 3);
    assert_eq!(r["events"][0]["fields"]["filename"], "a.txt");
    assert_eq!(r["events"][1]["fields"]["version"], 3);
    assert_eq!(r["events"][2]["timestamp_utc"], Value::Null);
    assert_eq!(r["events"][2]["fields"]["extents"][0]["length"], 64);
    b.extend([7, 0, 0, 0, 2, 0, 0, 0]);
    fs::write(&path, b).unwrap();
    let r = w.execute("parse_usn", &args);
    assert_eq!(r["coverage_complete"], false, "{r}");
    assert_eq!(r["report"]["parse_errors"], 1);
}
#[test]
fn timeline_mixed_sources_sorted_counted_and_hashed() {
    let t = tempdir().unwrap();
    let output = tempdir().unwrap();
    let csv = b"timestamp,msg\n2026-11-22T17:15:03Z,third\n2026-11-22T17:15:01Z,first\n";
    fs::write(t.path().join("a.csv"), csv).unwrap();
    fs::write(
        t.path().join("b.jsonl"),
        "{\"timestamp\":\"2026-11-22T19:15:02+02:00\",\"msg\":\"second\"}\n{\"msg\":\"unknown\"}\n",
    )
    .unwrap();
    let mut z = GzEncoder::new(
        fs::File::create(t.path().join("c.log.gz")).unwrap(),
        Compression::default(),
    );
    z.write_all(b"2026-11-22T17:15:00Z earliest\n").unwrap();
    z.finish().unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let args = json!({"sources":[{"path":"."}]});
    let r = w.execute_with_output("build_timeline", &args, Some(output.path()));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["summary"]["dated_exported"], 4);
    assert_eq!(r["summary"]["undated_exported"], 1);
    assert_eq!(r["summary"]["files_attempted"], 3);
    assert_eq!(r["coverage_complete"], false);
    let bytes = fs::read(r["outputs"]["csv"].as_str().unwrap()).unwrap();
    assert_eq!(
        r["summary"]["csv_sha256"],
        format!("{:x}", Sha256::digest(&bytes))
    );
    let mut reader = csv::Reader::from_reader(&bytes[..]);
    assert_eq!(reader.headers().unwrap().len(), 8);
    let rows: Vec<_> = reader.records().map(|x| x.unwrap()).collect();
    assert_eq!(rows.len(), 4);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(&row[0], format!("2026-11-22T17:15:0{i}Z"));
        assert_eq!(row.len(), 8);
    }
    assert_eq!(fs::read(t.path().join("a.csv")).unwrap(), csv);
    let r=w.execute_with_output("build_timeline",&json!({"sources":[{"path":"."}],"from":"2026-11-22T17:15:01Z","to":"2026-11-22T17:15:02Z"}),Some(output.path()));
    assert_eq!(r["summary"]["dated_exported"], 2, "{r}");
    assert_eq!(r["summary"]["undated_exported"], 1);
    assert_eq!(
        w.execute_with_output("build_timeline", &args, Some(t.path()))["ok"],
        false
    );
}
#[test]
fn malformed_binary_and_timestamp_inputs_are_explicit() {
    let t = tempdir().unwrap();
    fs::write(t.path().join("bad.bin"), b"invalid").unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    for name in ["parse_registry", "parse_evtx"] {
        let r = w.execute(name, &json!({"source":{"path":"bad.bin"}}));
        assert_eq!(r["ok"], false, "{name}: {r}");
        assert_eq!(r["coverage_complete"], false);
    }
    fs::write(
        t.path().join("a.csv"),
        "timestamp,x\n2026-11-22T19:15:00,hi\n",
    )
    .unwrap();
    let r = w.execute("parse_log", &json!({"source":{"path":"a.csv"}}));
    assert_eq!(r["report"]["undated_events"], 1, "{r}");
    assert_eq!(r["coverage_complete"], false);
}
#[test]
fn minimal_synthetic_registry_root_key() {
    let t = tempdir().unwrap();
    let mut b = vec![0; 8192];
    b[..4].copy_from_slice(b"regf");
    put32(&mut b, 4, 1);
    put32(&mut b, 8, 1);
    put64(&mut b, 12, EPOCH);
    put32(&mut b, 20, 1);
    put32(&mut b, 24, 5);
    put32(&mut b, 32, 1);
    put32(&mut b, 36, 32);
    put32(&mut b, 40, 4096);
    put32(&mut b, 44, 1);
    let sum = b[..508]
        .as_chunks::<4>()
        .0
        .iter()
        .fold(0u32, |a, x| a ^ u32::from_le_bytes(*x));
    put32(&mut b, 508, sum);
    b[4096..4100].copy_from_slice(b"hbin");
    put32(&mut b, 4104, 4096);
    let at = 4128;
    put32(&mut b, at, (-88i32) as u32);
    b[at + 4..at + 6].copy_from_slice(b"nk");
    put16(&mut b, at + 6, 0x24);
    put64(&mut b, at + 8, EPOCH);
    for o in [20, 32, 36, 44, 48, 52] {
        put32(&mut b, at + o, u32::MAX);
    }
    put16(&mut b, at + 76, 4);
    b[at + 80..at + 84].copy_from_slice(b"ROOT");
    put32(&mut b, at + 88, (8192 - at - 88) as u32);
    fs::write(t.path().join("SYSTEM"), b).unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let r = w.execute("parse_registry", &json!({"source":{"path":"SYSTEM"}}));
    assert_eq!(r["report"]["events_emitted"], 1, "{r}");
    assert_eq!(r["events"][0]["timestamp_utc"], "1970-01-01T00:00:00Z");
    assert!(
        r["events"][0]["fields"]["key_path"]
            .as_str()
            .unwrap()
            .ends_with("ROOT")
    );
}

#[test]
fn analysis_correlates_raw_and_structured_sources_and_keeps_gaps_visible() {
    let t = tempdir().unwrap();
    let out = tempdir().unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let raw = "2026-01-01T10:01:00+02:00 login failed user=demo src=192.0.2.1\nmissing time\n";
    fs::write(t.path().join("auth.log.1"), raw).unwrap();
    fs::write(t.path().join("app.jsonl"), "{\"timestamp\":\"2026-01-01T08:00:00Z\",\"user\":\"demo\",\"ip\":\"192.0.2.1\"}\ninvalid\n").unwrap();
    fs::write(t.path().join("disk.E01"), b"synthetic").unwrap();
    let r = w.execute_with_output(
        "analyze_logs",
        &json!({"sources":[{"path":"."}]}),
        Some(out.path()),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["coverage_complete"], false);
    assert_eq!(r["summary"]["dated_exported"], 2);
    assert_eq!(r["summary"]["undated_exported"], 1);
    assert_eq!(r["summary"]["files_skipped"], 1);
    assert_eq!(r["summary"]["parse_errors"], 1);
    assert_eq!(r["analysis"]["shared_keys_found"], 2);
    assert_eq!(
        r["analysis"]["cross_source"][0]["first"]["source"],
        "app.jsonl"
    );
    assert_eq!(
        r["analysis"]["cross_source"][0]["first_other_source"]["utc"],
        "2026-01-01T08:01:00Z"
    );
    assert_eq!(r["analysis"]["signals"][0]["pattern"], "login failed");
    for key in ["csv", "jsonl", "undated", "report", "analysis", "coverage"] {
        let path = std::path::Path::new(r["outputs"][key].as_str().unwrap());
        assert!(path.starts_with(out.path().canonicalize().unwrap()));
        assert!(path.is_file());
    }
    assert_eq!(
        fs::read_to_string(t.path().join("auth.log.1")).unwrap(),
        raw
    );
}

#[cfg(unix)]
#[test]
fn kdft_cli_receives_first_segment_and_returns_volume_offsets() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    let tools = tempdir().unwrap();
    let evidence = tempdir().unwrap();
    let exe = tools.path().join("kdft");
    fs::write(
        &exe,
        r#"#!/bin/sh
[ "$#" = 5 ] && [ "$1 $2 $3 $4" = "evidence partitions --json --path" ] || exit 1
[ -f "$5" ] && [ "${5##*/}" = "test image.E01" ] || exit 2
echo '[{"start_offset":1048576,"size_bytes":4194304,"filesystem":"unknown"}]'
"#,
    )
    .unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    for file in ["test image.E01", "test image.E02"] {
        fs::write(evidence.path().join(file), [0u8; 512]).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_bianka"))
        .env("BIANKA_KDFT", exe)
        .args(["tool", "--workspace"])
        .arg(evidence.path())
        .args(["partition_table", "--args", r#"{"path":"test image.E01"}"#])
        .output()
        .unwrap();
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{result}");
    assert_eq!(result["volumes"][0]["start_offset"], 1048576);
    assert_eq!(result["parser"], "KDFT");
}
