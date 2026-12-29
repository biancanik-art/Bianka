use bianka::tools::{Workspace, definitions};
use flate2::{Compression, write::GzEncoder};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, io::Write};
use tempfile::tempdir;

#[test]
fn recursive_gzip_search_and_evidence_references() {
    let temp = tempdir().unwrap();
    fs::create_dir(temp.path().join("nested")).unwrap();
    fs::write(temp.path().join("plain.log"), "one\nIOC=Contoso\nthree\n").unwrap();
    let gzip = temp.path().join("nested/event.log.gz");
    let mut enc = GzEncoder::new(fs::File::create(&gzip).unwrap(), Compression::default());
    enc.write_all(b"zero\nIOC=contoso\nIOC=contoso\n").unwrap();
    enc.finish().unwrap();
    let workspace = Workspace::new(temp.path(), false).unwrap();
    let result = workspace.execute(
        "search_text",
        &json!({"query":"IOC=contoso","case_sensitive":false,"max_matches":1,"count_all":true}),
    );
    assert_eq!(result["coverage_complete"], true, "{result}");
    assert_eq!(result["matching_lines"], 3);
    assert_eq!(result["returned_matches"], 1);
    assert_eq!(result["files_completed"], 2);
    let result = workspace.execute(
        "read_file",
        &json!({"path":"nested/event.log.gz","start_line":2,"max_lines":1}),
    );
    assert_eq!(result["lines"][0]["line"], 2);
    assert_eq!(result["lines"][0]["text"], "IOC=contoso");
    let hash = workspace.execute("sha256_file", &json!({"path":"nested/event.log.gz"}));
    assert_eq!(
        hash["sha256"],
        format!("{:x}", Sha256::digest(fs::read(gzip).unwrap()))
    );
    let list = workspace.execute("list_files", &json!({}));
    assert_eq!(list["files"].as_array().unwrap().len(), 2);
}
#[test]
fn search_limits_and_invalid_inputs_are_explicit() {
    let temp = tempdir().unwrap();
    fs::write(temp.path().join("a.log"), b"alpha\nalpha\nbeta\n").unwrap();
    fs::write(temp.path().join("b.log"), b"alpha\n").unwrap();
    let w = Workspace::new(temp.path(), false).unwrap();
    let match_cap = w.execute("search_text", &json!({"query":"alpha","max_matches":1}));
    assert_eq!(match_cap["stop_reason"], "match_limit");
    assert_eq!(match_cap["coverage_complete"], false);
    let byte_cap = w.execute(
        "search_text",
        &json!({"query":"alpha","max_bytes":3,"count_all":true}),
    );
    assert_eq!(byte_cap["stop_reason"], "byte_limit");
    assert_eq!(byte_cap["matching_lines"], 0);
    assert_eq!(byte_cap["skipped_long_or_partial_lines"], 1);
    let file_cap = w.execute(
        "search_text",
        &json!({"query":"alpha","max_files":1,"count_all":true}),
    );
    assert_eq!(file_cap["stop_reason"], "file_limit");
    assert_eq!(file_cap["files_completed"], 1);
    let invalid = w.execute("search_text", &json!({"query":"[","regex":true}));
    assert_eq!(invalid["ok"], false);
    let missing = w.execute("read_file", &json!({"path":"not-here"}));
    assert_eq!(missing["ok"], false);
}
#[test]
fn long_line_invalid_utf8_and_bad_gzip_do_not_look_complete() {
    let t = tempdir().unwrap();
    let mut text = vec![b'a'; 70_000];
    text.extend_from_slice(b" IOC\n\xffIOC\nIOC\n");
    fs::write(t.path().join("sample.log"), text).unwrap();
    fs::write(t.path().join("broken.gz"), b"not gzip").unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let r = w.execute("search_text", &json!({"query":"IOC","count_all":true}));
    assert_eq!(r["coverage_complete"], false, "{r}");
    assert_eq!(r["matching_lines"], 1);
    assert_eq!(r["skipped_long_or_partial_lines"], 1);
    assert_eq!(r["skipped_invalid_utf8_lines"], 1);
    assert_eq!(r["error_count"], 1);
    assert_eq!(r["matches"][0]["line"], 3);
}
#[test]
fn excerpt_contains_match_far_into_line() {
    let t = tempdir().unwrap();
    let line = format!("{}IOC{}\n", "x".repeat(5000), "y".repeat(5000));
    fs::write(t.path().join("a.log"), line).unwrap();
    let w = Workspace::new(t.path(), false).unwrap();
    let r = w.execute("search_text", &json!({"query":"IOC","count_all":true}));
    assert_eq!(r["matches"][0]["first_match_start_byte"], 5000);
    assert!(r["matches"][0]["text"].as_str().unwrap().contains("IOC"));
    assert_eq!(r["matches"][0]["snippet_truncated"], true);
}
#[test]
fn traversal_and_symlinks_are_refused() {
    let t = tempdir().unwrap();
    let inside = t.path().join("inside");
    fs::create_dir(&inside).unwrap();
    fs::write(t.path().join("outside.txt"), "outside").unwrap();
    let w = Workspace::new(&inside, false).unwrap();
    assert_eq!(
        w.execute("read_file", &json!({"path":"../outside.txt"}))["ok"],
        false
    );
    assert_eq!(
        w.execute("read_file", &json!({"path":t.path().join("outside.txt")}))["ok"],
        false
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(t.path().join("outside.txt"), inside.join("link")).unwrap();
        assert_eq!(w.execute("read_file", &json!({"path":"link"}))["ok"], false);
        let r = w.execute("search_text", &json!({"query":"outside"}));
        assert_eq!(r["skipped_symlinks"], 1);
        assert_eq!(r["coverage_complete"], false);
    }
}
#[test]
fn write_policy_and_hash_guard() {
    let t = tempdir().unwrap();
    let ro = Workspace::new(t.path(), false).unwrap();
    let rw = Workspace::new(t.path(), true).unwrap();
    assert!(
        !definitions(false)
            .iter()
            .any(|d| d["function"]["name"] == "write_file")
    );
    assert_eq!(
        ro.execute("write_file", &json!({"path":"a.txt","content":"first"}))["ok"],
        false
    );
    let created = rw.execute("write_file", &json!({"path":"a.txt","content":"first"}));
    assert_eq!(created["ok"], true);
    assert_eq!(
        rw.execute("write_file", &json!({"path":"a.txt","content":"wrong"}))["ok"],
        false
    );
    assert_eq!(
        rw.execute(
            "write_file",
            &json!({"path":"a.txt","content":"wrong","expected_sha256":"deadbeef"})
        )["ok"],
        false
    );
    let result = rw.execute(
        "write_file",
        &json!({"path":"a.txt","content":"second","expected_sha256":created["sha256"]}),
    );
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        fs::read_to_string(t.path().join("a.txt")).unwrap(),
        "second"
    );
    assert_eq!(
        rw.execute("write_file", &json!({"path":"../bad","content":"bad"}))["ok"],
        false
    );
}

#[test]
fn metadata_exact_edit_and_directory_creation_are_scoped() {
    let t = tempdir().unwrap();
    fs::write(t.path().join("code.rs"), "fn old() {}\n").unwrap();
    let w = Workspace::new(t.path(), true).unwrap();
    let info = w.execute("file_info", &json!({"path":"code.rs"}));
    assert_eq!(info["ok"], true, "{info}");
    assert_eq!(info["kind"], "file");
    let hash = w.execute("sha256_file", &json!({"path":"code.rs"}));
    let edit = w.execute(
        "replace_text",
        &json!({
            "path":"code.rs",
            "old_text":"old",
            "new_text":"new",
            "expected_sha256":hash["sha256"]
        }),
    );
    assert_eq!(edit["ok"], true, "{edit}");
    assert_eq!(
        fs::read_to_string(t.path().join("code.rs")).unwrap(),
        "fn new() {}\n"
    );
    let dir = w.execute("create_directory", &json!({"path":"nested"}));
    assert_eq!(dir["ok"], true, "{dir}");
    assert!(t.path().join("nested").is_dir());
    assert_eq!(
        w.execute("create_directory", &json!({"path":"../escape"}))["ok"],
        false
    );
}

#[test]
#[cfg(windows)]
fn native_powershell_script_runs_with_reduced_environment() {
    let t = tempdir().unwrap();
    fs::write(
        t.path().join("verify.ps1"),
        "if ($env:OPENAI_API_KEY) { exit 7 }\nSet-Content -LiteralPath 'proof.txt' -Value 'verified' -NoNewline\n",
    )
    .unwrap();
    unsafe { std::env::set_var("OPENAI_API_KEY", "synthetic-secret") };
    let result = bianka::terminal::execute(
        t.path(),
        &json!({
            "program":"powershell",
            "args":["-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-File","verify.ps1"],
            "timeout_seconds":30
        }),
    );
    unsafe { std::env::remove_var("OPENAI_API_KEY") };
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        fs::read_to_string(t.path().join("proof.txt")).unwrap(),
        "verified"
    );
}
