use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use flate2::read::MultiGzDecoder;
use regex::RegexBuilder;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

const MAX_LINE_BYTES: usize = 64 * 1024;
const MAX_SNIPPET_CHARS: usize = 1024;
const MAX_TOOL_RESULT: usize = 256 * 1024;
const DEFAULT_SEARCH_BYTES: u64 = 512 * 1024 * 1024;
const MAX_SEARCH_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_WRITE_BYTES: usize = 1024 * 1024;
const MAX_ERRORS: usize = 20;

fn function(name: &str, description: &str, required: &[&str], properties: Value) -> Value {
    json!({"type":"function", "function":{"name":name,"description":description,
        "parameters":{"type":"object","required":required,"additionalProperties":false,"properties":properties}}})
}
fn str_prop(description: &str) -> Value {
    json!({"type":"string","description":description})
}
fn int_prop(description: &str) -> Value {
    json!({"type":"integer","description":description})
}
fn bool_prop(description: &str) -> Value {
    json!({"type":"boolean","description":description})
}

pub fn definitions(allow_write: bool) -> Vec<Value> {
    let mut defs = vec![
        function(
            "list_files",
            "Recursively list regular files under a workspace-relative directory. No symlinks are followed.",
            &[],
            json!({
            "path":str_prop("Relative directory, default '.'"), "limit":int_prop("Maximum returned files, 1..500 (default 100)")}),
        ),
        function(
            "read_file",
            "Read UTF-8 text lines (also decompress .gz). Never use for disk images; use partition_table instead. Returns 1-based line numbers and coverage limits.",
            &["path"],
            json!({
            "path":str_prop("Workspace-relative regular file"), "start_line":int_prop("First line, default 1"), "max_lines":int_prop("1..100, default 40")}),
        ),
        function(
            "search_text",
            "Recursively search UTF-8 or .gz text for literal or Rust-regex matches; reports exact line references and incomplete coverage. Use count_all to keep scanning after the returned match cap.",
            &["query"],
            json!({
            "path":str_prop("Relative file or directory, default '.'"),"query":str_prop("Literal text or regex, max 4096 bytes"),"regex":bool_prop("Interpret query as Rust regex (default false)"),"case_sensitive":bool_prop("Default true"),"suffix":str_prop("Optional case-insensitive filename suffix, e.g. '.log'"),"max_matches":int_prop("Returned matches, 1..100, default 40"),"max_files":int_prop("1..100000, default 10000"),"max_bytes":int_prop("Total decompressed bytes scanned, 1..8589934592, default 536870912"),"count_all":bool_prop("Continue scanning after match-return cap, default false")}),
        ),
        function(
            "partition_table",
            "Read partition layout from a RAW disk image or segmented E01 using KDFT or Sleuth Kit. Supply first segment only. Null partition number means whole-image filesystem. Never use read_file for E01.",
            &["path"],
            json!({"path":str_prop("Workspace-relative first E01 segment or single RAW image")}),
        ),
        function(
            "sha256_file",
            "Compute SHA-256 of exact on-disk bytes, including compressed bytes of .gz files. Never edits the file.",
            &["path"],
            json!({"path":str_prop("Workspace-relative regular file")}),
        ),
        function(
            "file_info",
            "Read metadata for one workspace-relative regular file or directory without following links.",
            &["path"],
            json!({"path":str_prop("Workspace-relative file or directory")}),
        ),
    ];
    if allow_write {
        defs.push(function("write_file", "Create a UTF-8 file or replace a file only if its current SHA-256 matches expected_sha256. Parent must exist. Maximum 1 MiB. No writes in DFIR mode.", &["path","content"],json!({
            "path":str_prop("Workspace-relative file path"),"content":str_prop("Complete new file content"),"expected_sha256":str_prop("Required for replacing an existing file; omit for creating a new file")})));
        defs.push(function("replace_text", "Replace one exact UTF-8 text occurrence in an existing file, guarded by its current SHA-256. Set replace_all only when every exact occurrence should change. Maximum resulting file size is 1 MiB.", &["path","old_text","new_text","expected_sha256"],json!({
            "path":str_prop("Workspace-relative regular file"),"old_text":str_prop("Exact existing text"),"new_text":str_prop("Replacement text"),"expected_sha256":str_prop("SHA-256 returned by sha256_file or a recent write"),"replace_all":bool_prop("Replace every exact occurrence; default false and requires exactly one match")})));
        defs.push(function("create_directory", "Create one workspace-relative directory. Its parent must already exist and links are refused.", &["path"],json!({
            "path":str_prop("Workspace-relative new directory")})));
    }
    defs
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    path: Option<String>,
    limit: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    path: String,
    start_line: Option<u64>,
    max_lines: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    path: Option<String>,
    query: String,
    regex: Option<bool>,
    case_sensitive: Option<bool>,
    suffix: Option<String>,
    max_matches: Option<usize>,
    max_files: Option<usize>,
    max_bytes: Option<u64>,
    count_all: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathArgs {
    path: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteArgs {
    path: String,
    content: String,
    expected_sha256: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaceArgs {
    path: String,
    old_text: String,
    new_text: String,
    expected_sha256: String,
    replace_all: Option<bool>,
}
fn args<T: DeserializeOwned>(v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).context("invalid tool arguments")
}

#[cfg(any(windows, test))]
fn windows_component_safe(s: &str) -> bool {
    if s.contains(':')
        || s.ends_with('.')
        || s.ends_with(' ')
        || s.contains('\\')
        || s.contains('/')
    {
        return false;
    }
    let base = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let numbered_device = ["COM", "LPT"].into_iter().any(|prefix| {
        base.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    !matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !numbered_device
}
pub(crate) fn is_link_or_reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}
#[cfg(test)]
#[test]
fn rejects_windows_devices_and_alternate_streams() {
    for name in [
        "CON",
        "con.txt",
        "NUL",
        "com1.log",
        "lpt².txt",
        "file:stream",
        "file.",
        "file ",
    ] {
        assert!(!windows_component_safe(name), "{name}");
    }
    for name in ["normal.log", "computer.txt", "lpt10.log"] {
        assert!(windows_component_safe(name), "{name}");
    }
}

#[derive(Debug)]
pub struct Workspace {
    root: PathBuf,
    allow_write: bool,
}

impl Workspace {
    pub fn new(root: &Path, allow_write: bool) -> Result<Self> {
        let root = root.canonicalize().context("resolve workspace")?;
        ensure!(root.is_dir(), "workspace must be a directory");
        Ok(Self { root, allow_write })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string()
    }

    // Refuse absolute paths, parent traversal and symlinks. Canonicalization also
    // verifies containment for existing targets. This is not an OS sandbox and
    // assumes no concurrent hostile mutation of the workspace.
    pub(crate) fn resolve(&self, path: &str, allow_missing_leaf: bool) -> Result<PathBuf> {
        ensure!(
            !path.is_empty() && path.len() <= 4096,
            "invalid path length"
        );
        let components: Vec<_> = Path::new(path).components().collect();
        let mut current = self.root.clone();
        for (i, component) in components.iter().enumerate() {
            match component {
                Component::CurDir => continue,
                Component::Normal(part) => {
                    #[cfg(windows)]
                    ensure!(
                        windows_component_safe(&part.to_string_lossy()),
                        "unsafe or reserved Windows path component"
                    );
                    current.push(part);
                    match fs::symlink_metadata(&current) {
                        Ok(meta) => {
                            ensure!(
                                !is_link_or_reparse(&meta),
                                "symbolic links or reparse points are not allowed"
                            );
                            let canonical = current.canonicalize()?;
                            ensure!(canonical.starts_with(&self.root), "path escapes workspace");
                        }
                        Err(error)
                            if allow_missing_leaf
                                && i + 1 == components.len()
                                && error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(error)
                                .with_context(|| format!("access {}", self.relative(&current)));
                        }
                    }
                }
                _ => bail!("absolute paths and parent traversal are not allowed"),
            }
        }
        Ok(current)
    }

    pub(crate) fn regular(&self, path: &str) -> Result<PathBuf> {
        let resolved = self.resolve(path, false)?;
        ensure!(
            fs::symlink_metadata(&resolved)?.is_file(),
            "not a regular file"
        );
        Ok(resolved)
    }

    pub fn execute(&self, name: &str, arguments: &Value) -> Value {
        self.execute_with_output(name, arguments, None)
    }
    pub fn execute_with_output(
        &self,
        name: &str,
        arguments: &Value,
        output: Option<&Path>,
    ) -> Value {
        let result = match name {
            "list_files" => args(arguments).and_then(|a| self.list(a)),
            "read_file" => args(arguments).and_then(|a| self.read(a)),
            "search_text" => args(arguments).and_then(|a| self.search(a)),
            "sha256_file" => args::<PathArgs>(arguments).and_then(|a| self.hash(a)),
            "file_info" => args::<PathArgs>(arguments).and_then(|a| self.info(a)),
            "partition_table" => crate::dfir::disk::partition_table(self, arguments),
            other if crate::dfir::handles(other) => {
                crate::dfir::execute(self, other, arguments, output)
            }
            "write_file" if self.allow_write => args(arguments).and_then(|a| self.write(a)),
            "write_file" => Err(anyhow::anyhow!("workspace writes are disabled")),
            "replace_text" if self.allow_write => args(arguments).and_then(|a| self.replace(a)),
            "replace_text" => Err(anyhow::anyhow!("workspace writes are disabled")),
            "create_directory" if self.allow_write => {
                args::<PathArgs>(arguments).and_then(|a| self.mkdir(a))
            }
            "create_directory" => Err(anyhow::anyhow!("workspace writes are disabled")),
            _ => Err(anyhow::anyhow!("unknown tool: {name}")),
        };
        match result {
            Ok(value)
                if serde_json::to_vec(&value)
                    .map(|v| v.len() <= MAX_TOOL_RESULT)
                    .unwrap_or(false) =>
            {
                value
            }
            Ok(_) => {
                json!({"ok":false,"error":"tool result exceeded 256 KiB; retry with a narrower limit","coverage_complete":false})
            }
            Err(error) => {
                json!({"ok":false,"error":format!("{error:#}"),"coverage_complete":false})
            }
        }
    }

    fn list(&self, args: ListArgs) -> Result<Value> {
        let limit = args.limit.unwrap_or(100);
        ensure!((1..=500).contains(&limit), "limit must be 1..500");
        let path = self.resolve(args.path.as_deref().unwrap_or("."), false)?;
        ensure!(path.is_dir(), "not a directory");
        let mut files = vec![];
        let mut errors = Errors::default();
        let mut skipped_symlinks = 0u64;
        let mut skipped_special = 0u64;
        let mut truncated = false;
        for entry in WalkDir::new(&path)
            .follow_links(false)
            .min_depth(1)
            .sort_by_file_name()
        {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    errors.add(e.to_string());
                    continue;
                }
            };
            if entry.file_type().is_symlink() {
                skipped_symlinks += 1;
                continue;
            }
            if entry.file_type().is_dir() {
                continue;
            }
            if !entry.file_type().is_file() {
                skipped_special += 1;
                continue;
            }
            if files.len() == limit {
                truncated = true;
                break;
            }
            let rel = self.relative(entry.path());
            match self.regular(&rel).and_then(|p| Ok(fs::metadata(p)?)) {
                Ok(meta) => {
                    let modified = meta
                        .modified()
                        .ok()
                        .map(|t| DateTime::<Utc>::from(t).to_rfc3339());
                    files.push(json!({"path":rel,"bytes":meta.len(),"modified_utc":modified}));
                }
                Err(error) => errors.add(format!("{rel}: {error:#}")),
            }
        }
        Ok(
            json!({"ok":true,"files":files,"limited":truncated,"skipped_symlinks":skipped_symlinks,"skipped_special":skipped_special,"error_count":errors.count,"errors":errors.samples,
            "coverage_complete":!truncated && errors.count==0 && skipped_symlinks==0 && skipped_special==0}),
        )
    }

    fn read(&self, args: ReadArgs) -> Result<Value> {
        let first = args.start_line.unwrap_or(1);
        let max = args.max_lines.unwrap_or(40);
        ensure!(
            first > 0 && (1..=100).contains(&max),
            "start_line must be >=1 and max_lines must be 1..100"
        );
        let path = self.regular(&args.path)?;
        let mut reader = text_reader(&path)?;
        let mut remaining = 128 * 1024 * 1024u64;
        let mut line_number = 0u64;
        let mut lines = vec![];
        let mut reached_eof = false;
        while remaining > 0 && lines.len() < max {
            let Some(line) = next_line(&mut reader, &mut remaining)? else {
                reached_eof = true;
                break;
            };
            line_number += 1;
            if line_number < first {
                continue;
            }
            let invalid_utf8 = std::str::from_utf8(&line.bytes).is_err();
            let (text, snippet_truncated) = snippet(&String::from_utf8_lossy(&line.bytes));
            lines.push(json!({"line":line_number,"text":text,"truncated":line.truncated || snippet_truncated,"utf8_lossy":invalid_utf8}));
        }
        let byte_limit_reached = remaining == 0;
        Ok(
            json!({"ok":true,"path":self.relative(&path),"lines":lines,"last_line_scanned":line_number,"next_line":if reached_eof{None}else{Some(line_number+1)},
            "eof_reached":reached_eof,"byte_limit_reached":byte_limit_reached,"coverage_complete":reached_eof && !byte_limit_reached && first==1 && lines.iter().all(|l| l["truncated"]==false && l["utf8_lossy"]==false)}),
        )
    }

    fn search(&self, args: SearchArgs) -> Result<Value> {
        ensure!(
            !args.query.is_empty() && args.query.len() <= 4096,
            "query must contain 1..4096 bytes"
        );
        let max_matches = args.max_matches.unwrap_or(40);
        let max_files = args.max_files.unwrap_or(10000);
        let max_bytes = args.max_bytes.unwrap_or(DEFAULT_SEARCH_BYTES);
        let count_all = args.count_all.unwrap_or(false);
        ensure!(
            (1..=100).contains(&max_matches)
                && (1..=100000).contains(&max_files)
                && (1..=MAX_SEARCH_BYTES).contains(&max_bytes),
            "search limits out of range"
        );
        let pattern = if args.regex.unwrap_or(false) {
            args.query.clone()
        } else {
            regex::escape(&args.query)
        };
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!args.case_sensitive.unwrap_or(true))
            .size_limit(8 * 1024 * 1024)
            .build()
            .context("invalid regex")?;
        let root = self.resolve(args.path.as_deref().unwrap_or("."), false)?;
        ensure!(
            root.is_file() || root.is_dir(),
            "path is not a regular file or directory"
        );
        let suffix = args.suffix.as_ref().map(|s| s.to_ascii_lowercase());
        let mut out = SearchResult::new(max_bytes);
        for entry in WalkDir::new(&root).follow_links(false).sort_by_file_name() {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    out.errors.add(e.to_string());
                    continue;
                }
            };
            if entry.file_type().is_symlink() {
                out.skipped_symlinks += 1;
                continue;
            }
            if entry.file_type().is_dir() {
                continue;
            }
            if !entry.file_type().is_file() {
                out.skipped_special += 1;
                continue;
            }
            if let Some(suffix) = &suffix
                && !entry
                    .file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(suffix)
            {
                out.filtered_files += 1;
                continue;
            }
            if out.files_started >= max_files as u64 {
                out.stop = Some("file_limit");
                break;
            }
            if out.remaining == 0 {
                out.stop = Some("byte_limit");
                break;
            }
            out.files_started += 1;
            let rel = self.relative(entry.path());
            let result = (|| -> Result<bool> {
                let file = self.regular(&rel)?;
                let mut reader = text_reader(&file)?;
                let mut number = 0u64;
                while out.remaining > 0 {
                    let Some(line) = next_line(&mut reader, &mut out.remaining)? else {
                        return Ok(true);
                    };
                    number += 1;
                    out.lines_seen += 1;
                    if line.truncated {
                        out.skipped_long_lines += 1;
                        continue;
                    }
                    let text = match std::str::from_utf8(&line.bytes) {
                        Ok(text) => text,
                        Err(_) => {
                            out.skipped_invalid_utf8 += 1;
                            continue;
                        }
                    };
                    if let Some(found) = re.find(text) {
                        out.matching_lines += 1;
                        if out.matches.len() < max_matches {
                            let (text, offset, truncated) = match_excerpt(text, found.start());
                            out.matches.push(json!({"path":rel,"line":number,"text":text,"snippet_start_byte":offset,"first_match_start_byte":found.start(),"first_match_end_byte":found.end(),"snippet_truncated":truncated}));
                        }
                        if !count_all && out.matches.len() == max_matches {
                            out.stop = Some("match_limit");
                            return Ok(false);
                        }
                    }
                }
                out.stop = Some("byte_limit");
                Ok(false)
            })();
            match result {
                Ok(true) => out.files_completed += 1,
                Ok(false) => {}
                Err(error) => out.errors.add(format!("{rel}: {error:#}")),
            }
            if out.stop.is_some() {
                break;
            }
        }
        let coverage = out.stop.is_none()
            && out.errors.count == 0
            && out.skipped_long_lines == 0
            && out.skipped_invalid_utf8 == 0
            && out.skipped_symlinks == 0
            && out.skipped_special == 0;
        Ok(
            json!({"ok":true,"query":args.query,"regex":args.regex.unwrap_or(false),"case_sensitive":args.case_sensitive.unwrap_or(true),"suffix":args.suffix,
            "matches":out.matches,"matching_lines":out.matching_lines,"returned_matches":out.matches.len(),"files_started":out.files_started,"files_completed":out.files_completed,"filtered_files":out.filtered_files,
            "bytes_scanned_decompressed":max_bytes-out.remaining,"lines_seen":out.lines_seen,"skipped_long_or_partial_lines":out.skipped_long_lines,"skipped_invalid_utf8_lines":out.skipped_invalid_utf8,
            "skipped_symlinks":out.skipped_symlinks,"skipped_special":out.skipped_special,"stop_reason":out.stop,"error_count":out.errors.count,"errors":out.errors.samples,"coverage_complete":coverage}),
        )
    }

    fn hash(&self, args: PathArgs) -> Result<Value> {
        let path = self.regular(&args.path)?;
        let (hash, bytes, stable) = hash_file(&path)?;
        Ok(
            json!({"ok":true,"path":self.relative(&path),"sha256":hash,"bytes_read":bytes,"size_and_mtime_unchanged":stable}),
        )
    }

    fn info(&self, args: PathArgs) -> Result<Value> {
        let path = self.resolve(&args.path, false)?;
        let metadata = fs::symlink_metadata(&path)?;
        ensure!(!is_link_or_reparse(&metadata), "links are not allowed");
        ensure!(
            metadata.is_file() || metadata.is_dir(),
            "path is not a regular file or directory"
        );
        let modified = metadata
            .modified()
            .ok()
            .map(|t| DateTime::<Utc>::from(t).to_rfc3339());
        Ok(json!({
            "ok":true,
            "path":self.relative(&path),
            "kind":if metadata.is_dir(){"directory"}else{"file"},
            "bytes":if metadata.is_file(){Some(metadata.len())}else{None},
            "modified_utc":modified,
            "readonly":metadata.permissions().readonly()
        }))
    }

    fn replace(&self, args: ReplaceArgs) -> Result<Value> {
        ensure!(self.allow_write, "workspace writes disabled");
        ensure!(!args.old_text.is_empty(), "old_text must not be empty");
        ensure!(
            args.old_text.len() <= MAX_WRITE_BYTES && args.new_text.len() <= MAX_WRITE_BYTES,
            "replacement text exceeds 1 MiB"
        );
        let path = self.regular(&args.path)?;
        let (actual, _, stable) = hash_file(&path)?;
        ensure!(
            stable && actual.eq_ignore_ascii_case(&args.expected_sha256),
            "target changed or SHA-256 mismatch; refusing to edit"
        );
        let content = fs::read_to_string(&path).context("file must be UTF-8 text")?;
        ensure!(content.len() <= MAX_WRITE_BYTES, "file exceeds 1 MiB");
        let count = content.matches(&args.old_text).count();
        ensure!(count > 0, "old_text was not found");
        let replace_all = args.replace_all.unwrap_or(false);
        ensure!(
            replace_all || count == 1,
            "old_text matched {count} times; provide a unique block or set replace_all"
        );
        let updated = if replace_all {
            content.replace(&args.old_text, &args.new_text)
        } else {
            content.replacen(&args.old_text, &args.new_text, 1)
        };
        ensure!(updated.len() <= MAX_WRITE_BYTES, "result exceeds 1 MiB");
        let result = self.write(WriteArgs {
            path: args.path,
            content: updated,
            expected_sha256: Some(actual),
        })?;
        Ok(json!({
            "ok":true,
            "path":result["path"],
            "replacements":if replace_all{count}else{1},
            "previous_sha256":result["previous_sha256"],
            "sha256":result["sha256"],
            "bytes_written":result["bytes_written"]
        }))
    }

    fn mkdir(&self, args: PathArgs) -> Result<Value> {
        ensure!(self.allow_write, "workspace writes disabled");
        let path = self.resolve(&args.path, true)?;
        ensure!(path != self.root, "cannot create the workspace root");
        ensure!(!path.exists(), "target already exists");
        ensure!(
            path.parent().is_some_and(Path::is_dir),
            "parent directory must already exist"
        );
        fs::create_dir(&path)?;
        Ok(json!({"ok":true,"path":self.relative(&path),"created":true}))
    }

    fn write(&self, args: WriteArgs) -> Result<Value> {
        ensure!(self.allow_write, "workspace writes disabled");
        ensure!(args.content.len() <= MAX_WRITE_BYTES, "write exceeds 1 MiB");
        let path = self.resolve(&args.path, true)?;
        ensure!(path != self.root, "cannot write workspace root");
        let parent = path.parent().context("missing parent")?;
        ensure!(parent.is_dir(), "parent directory must already exist");
        let existing = path.exists();
        let mut previous_hash = None;
        if existing {
            ensure!(
                fs::symlink_metadata(&path)?.is_file(),
                "existing target is not a regular file"
            );
            let expected = args
                .expected_sha256
                .as_deref()
                .context("replacement requires expected_sha256 from a recent hash")?;
            let (actual, _, stable) = hash_file(&path)?;
            ensure!(
                stable && expected.eq_ignore_ascii_case(&actual),
                "target changed or SHA-256 mismatch; refusing to overwrite"
            );
            previous_hash = Some(actual);
        } else {
            ensure!(
                args.expected_sha256.is_none(),
                "target does not exist but replacement hash was supplied"
            );
        }
        let mut temp = NamedTempFile::new_in(parent)?;
        temp.write_all(args.content.as_bytes())?;
        temp.as_file().sync_all()?;
        if existing {
            temp.as_file()
                .set_permissions(fs::metadata(&path)?.permissions())?;
            let (actual, _, stable) = hash_file(&path)?;
            ensure!(
                stable && previous_hash.as_deref() == Some(actual.as_str()),
                "target changed before replacement"
            );
            temp.persist(&path).context("replace file")?;
        } else {
            temp.persist_noclobber(&path)
                .context("create file without overwriting existing target")?;
        }
        let new_hash = format!("{:x}", Sha256::digest(args.content.as_bytes()));
        Ok(
            json!({"ok":true,"path":self.relative(&path),"created":!existing,"previous_sha256":previous_hash,"sha256":new_hash,"bytes_written":args.content.len()}),
        )
    }
}

#[derive(Default)]
struct Errors {
    count: u64,
    samples: Vec<String>,
}
impl Errors {
    fn add(&mut self, message: String) {
        self.count += 1;
        if self.samples.len() < MAX_ERRORS {
            self.samples.push(message.chars().take(500).collect());
        }
    }
}
struct SearchResult {
    matches: Vec<Value>,
    matching_lines: u64,
    files_started: u64,
    files_completed: u64,
    filtered_files: u64,
    remaining: u64,
    lines_seen: u64,
    skipped_long_lines: u64,
    skipped_invalid_utf8: u64,
    skipped_symlinks: u64,
    skipped_special: u64,
    errors: Errors,
    stop: Option<&'static str>,
}
impl SearchResult {
    fn new(remaining: u64) -> Self {
        Self {
            matches: vec![],
            matching_lines: 0,
            files_started: 0,
            files_completed: 0,
            filtered_files: 0,
            remaining,
            lines_seen: 0,
            skipped_long_lines: 0,
            skipped_invalid_utf8: 0,
            skipped_symlinks: 0,
            skipped_special: 0,
            errors: Errors::default(),
            stop: None,
        }
    }
}
struct Line {
    bytes: Vec<u8>,
    truncated: bool,
}

/// Read at most MAX_LINE_BYTES into memory; drain excess bytes up to the
/// shared scan budget. A line cut at the byte cap is never counted as a match.
fn next_line(reader: &mut dyn BufRead, remaining: &mut u64) -> Result<Option<Line>> {
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut consumed = 0u64;
    while *remaining > 0 {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            break;
        }
        let len = buffer
            .len()
            .min((*remaining).min(usize::MAX as u64) as usize);
        let available = &buffer[..len];
        let newline = available.iter().position(|&b| b == b'\n');
        let take = newline.map(|n| n + 1).unwrap_or(len);
        let content_len = if newline.is_some() { take - 1 } else { take };
        let copy = content_len.min(MAX_LINE_BYTES.saturating_sub(bytes.len()));
        bytes.extend_from_slice(&available[..copy]);
        if copy < content_len {
            truncated = true;
        }
        reader.consume(take);
        *remaining -= take as u64;
        consumed += take as u64;
        if newline.is_some() {
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            return Ok(Some(Line { bytes, truncated }));
        }
    }
    if consumed == 0 {
        return Ok(None);
    }
    if *remaining == 0 {
        truncated = true;
    }
    Ok(Some(Line { bytes, truncated }))
}
fn text_reader(path: &Path) -> Result<Box<dyn BufRead>> {
    ensure!(
        !crate::dfir::disk::is_disk_image(path),
        "Disk image is not text evidence; use partition_table with the first E01 or RAW image"
    );
    let file = File::open(path)?;
    if path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("gz"))
    {
        Ok(Box::new(BufReader::new(MultiGzDecoder::new(file))))
    } else {
        Ok(Box::new(BufReader::new(file)))
    }
}
fn snippet(text: &str) -> (String, bool) {
    let mut iter = text.chars();
    let excerpt: String = iter.by_ref().take(MAX_SNIPPET_CHARS).collect();
    (excerpt, iter.next().is_some())
}
fn match_excerpt(text: &str, match_start: usize) -> (String, usize, bool) {
    // Center bounded output around the actual match instead of only returning
    // the beginning of a potentially very long JSON log line.
    let prefix = &text[..match_start];
    let offset = prefix
        .char_indices()
        .rev()
        .nth(MAX_SNIPPET_CHARS / 4)
        .map(|(i, _)| i)
        .unwrap_or(0);
    let (piece, tail_cut) = snippet(&text[offset..]);
    (piece, offset, offset > 0 || tail_cut)
}
fn hash_file(path: &Path) -> Result<(String, u64, bool)> {
    let mut file = File::open(path)?;
    let before = file.metadata()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let after = file.metadata()?;
    let current = fs::metadata(path)?;
    let stable = before.len() == after.len()
        && before.len() == current.len()
        && before.len() == total
        && before.modified().is_ok()
        && before.modified().ok() == after.modified().ok()
        && before.modified().ok() == current.modified().ok();
    Ok((format!("{:x}", hasher.finalize()), total, stable))
}
