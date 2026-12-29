//! External merge-sort timeline. Undated rows are preserved separately instead
//! of assigning invented time. The only writes are inside private harness state.
use super::{
    Event, Format, MAX_SCAN, Report, Source, bounds, infer, matches_event, scan, utc_string,
};
use crate::tools::{Workspace, is_link_or_reparse};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
};
use walkdir::WalkDir;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    sources: Vec<Source>,
    from: Option<String>,
    to: Option<String>,
    query: Option<String>,
    max_files: Option<usize>,
    max_records_per_file: Option<u64>,
    max_events: Option<u64>,
}
fn key(e: &Event) -> (DateTime<Utc>, &str, &str, &str) {
    (
        e.timestamp_utc.expect("only dated rows in sort"),
        &e.source_path,
        &e.locator,
        &e.time_kind,
    )
}
struct Sorter<'a> {
    dir: &'a Path,
    rows: Vec<Event>,
    bytes: usize,
    runs: Vec<PathBuf>,
}
impl<'a> Sorter<'a> {
    fn new(dir: &'a Path) -> Self {
        Self {
            dir,
            rows: vec![],
            bytes: 0,
            runs: vec![],
        }
    }
    fn push(&mut self, e: Event) -> Result<()> {
        self.bytes += serde_json::to_vec(&e)?.len();
        self.rows.push(e);
        if self.rows.len() >= 20000 || self.bytes >= 16 * 1024 * 1024 {
            self.flush()?
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.rows.is_empty() {
            return Ok(());
        }
        self.rows.sort_by(|a, b| key(a).cmp(&key(b)));
        let path = self.dir.join(format!("sort-{:06}.jsonl", self.runs.len()));
        let mut out = BufWriter::new(File::create(&path)?);
        for row in self.rows.drain(..) {
            serde_json::to_writer(&mut out, &row)?;
            out.write_all(b"\n")?
        }
        out.flush()?;
        self.bytes = 0;
        self.runs.push(path);
        Ok(())
    }
}
fn next_event(r: &mut BufReader<File>) -> Result<Option<Event>> {
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&line)?))
}
fn owned_key(e: &Event, i: usize) -> (DateTime<Utc>, String, String, String, usize) {
    let (t, s, l, k) = key(e);
    (t, s.into(), l.into(), k.into(), i)
}
fn merge(runs: &[PathBuf], mut consume: impl FnMut(Event) -> Result<()>) -> Result<u64> {
    let mut readers: Vec<_> = runs
        .iter()
        .map(|p| File::open(p).map(BufReader::new))
        .collect::<std::io::Result<_>>()?;
    let mut pending: Vec<Option<Event>> = Vec::new();
    let mut queue = BTreeSet::new();
    for (i, r) in readers.iter_mut().enumerate() {
        let e = next_event(r)?;
        if let Some(row) = &e {
            queue.insert(owned_key(row, i));
        }
        pending.push(e)
    }
    let mut count = 0;
    while let Some((_, _, _, _, i)) = queue.pop_first() {
        let e = pending[i].take().context("missing merge row")?;
        consume(e)?;
        count += 1;
        let e = next_event(&mut readers[i])?;
        if let Some(row) = &e {
            queue.insert(owned_key(row, i));
        }
        pending[i] = e;
    }
    Ok(count)
}
// Merge limited groups before opening final streams, avoiding OS descriptor exhaustion.
fn compact_runs(mut runs: Vec<PathBuf>, dir: &Path) -> Result<Vec<PathBuf>> {
    let mut pass = 0;
    while runs.len() > 64 {
        let mut next = Vec::new();
        for (i, group) in runs.chunks(64).enumerate() {
            let path = dir.join(format!("merge-{pass}-{i}.jsonl"));
            let mut out = BufWriter::new(File::create(&path)?);
            merge(group, |e| {
                serde_json::to_writer(&mut out, &e)?;
                out.write_all(b"\n")?;
                Ok(())
            })?;
            out.flush()?;
            for p in group {
                fs::remove_file(p)?;
            }
            next.push(path)
        }
        runs = next;
        pass += 1
    }
    Ok(runs)
}
fn safe_cell(v: &str) -> String {
    if v.trim_start_matches([' ', '\t', '\r', '\n'])
        .starts_with(['=', '+', '-', '@'])
        || v.starts_with(['\t', '\r', '\n'])
    {
        format!("'{v}")
    } else {
        v.to_owned()
    }
}
fn hash(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    let mut f = File::open(path)?;
    let mut b = [0; 65536];
    loop {
        let n = f.read(&mut b)?;
        if n == 0 {
            break;
        }
        h.update(&b[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
fn discover(
    workspace: &Workspace,
    sources: &[Source],
    limit: usize,
    diagnostics: &mut Vec<String>,
) -> Result<(Vec<Source>, u64, bool)> {
    let mut selected = Vec::new();
    let refused = std::cell::Cell::new(0u64);
    let mut seen = HashSet::new();
    let mut skipped = 0u64;
    for source in sources {
        let path = match workspace.resolve(&source.path, false) {
            Ok(p) => p,
            Err(e) => {
                skipped += 1;
                if diagnostics.len() < 20 {
                    diagnostics.push(format!("{}: {e:#}", source.path))
                }
                continue;
            }
        };
        if path.is_file() {
            if selected.len() >= limit {
                return Ok((selected, skipped + refused.get(), true));
            }
            if !seen.insert(path) {
                skipped += 1;
                if diagnostics.len() < 20 {
                    diagnostics.push(format!("duplicate source {}", source.path));
                }
                continue;
            }
            selected.push(source.clone());
            continue;
        }
        if !path.is_dir() {
            skipped += 1;
            continue;
        }
        for entry in WalkDir::new(&path)
            .follow_links(false)
            .min_depth(1)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                let allowed = fs::symlink_metadata(e.path()).is_ok_and(|m| !is_link_or_reparse(&m));
                if !allowed {
                    refused.set(refused.get() + 1);
                }
                allowed
            })
        {
            let e = match entry {
                Ok(e) => e,
                Err(e) => {
                    skipped += 1;
                    if diagnostics.len() < 20 {
                        diagnostics.push(e.to_string())
                    }
                    continue;
                }
            };
            if !e.file_type().is_file() {
                continue;
            }
            let mut item = source.clone();
            item.path = workspace.relative(e.path());
            if item.format == Format::Auto {
                if let Some(f) = infer(e.path()) {
                    item.format = f
                } else {
                    skipped += 1;
                    if diagnostics.len() < 20 {
                        diagnostics.push(format!("unsupported artifact name: {}", item.path))
                    }
                    continue;
                }
            }
            if selected.len() >= limit {
                return Ok((selected, skipped + refused.get(), true));
            }
            if !seen.insert(e.path().to_path_buf()) {
                skipped += 1;
                continue;
            }
            selected.push(item)
        }
    }
    if refused.get() > 0 && diagnostics.len() < 20 {
        diagnostics.push(format!(
            "{} links, reparse points or inaccessible metadata skipped",
            refused.get()
        ));
    }
    Ok((selected, skipped + refused.get(), false))
}
pub(super) fn build(
    analyze: bool,
    workspace: &Workspace,
    args: &Value,
    output: &Path,
) -> Result<Value> {
    let a: Args = serde_json::from_value(args.clone())?;
    ensure!(
        !a.sources.is_empty() && a.sources.len() <= 1000,
        "provide 1..1000 source specifications"
    );
    let max_files = a.max_files.unwrap_or(10000);
    ensure!((1..=100000).contains(&max_files), "max_files 1..100000");
    let max_records = a.max_records_per_file.unwrap_or(5_000_000);
    ensure!(
        (1..=MAX_SCAN).contains(&max_records),
        "max_records_per_file out of range"
    );
    let max_events = a.max_events.unwrap_or(10_000_000);
    ensure!(
        (1..=MAX_SCAN).contains(&max_events),
        "max_events out of range"
    );
    let (from, to) = bounds(a.from.as_deref(), a.to.as_deref())?;
    let query = a.query.map(|q| q.to_lowercase());
    ensure!(
        query.as_ref().is_none_or(|s| s.len() <= 4096),
        "query too long"
    );
    let root = output.canonicalize()?;
    ensure!(
        !root.starts_with(workspace.root()),
        "timeline output directory must be outside evidence workspace"
    );
    let dir = tempfile::Builder::new()
        .prefix("timeline-")
        .tempdir_in(root)?;
    let run_dir = dir.path().join("sort");
    fs::create_dir(&run_dir)?;
    let mut discovery_errors = Vec::new();
    let (sources, skipped, discovery_limited) =
        discover(workspace, &a.sources, max_files, &mut discovery_errors)?;
    let mut reports = Vec::new();
    let mut report_preview = Vec::new();
    let mut sorter = Sorter::new(&run_dir);
    let undated_path = dir.path().join("undated.jsonl");
    let mut undated_out = BufWriter::new(File::create(&undated_path)?);
    let mut dated = 0u64;
    let mut undated = 0u64;
    let mut filtered = 0u64;
    let mut events_limited = false;
    let mut examined = 0u64;
    let mut errors = 0u64;
    let mut warnings = 0u64;
    let mut details_truncated = 0u64;
    let mut complete = !discovery_limited && skipped == 0;
    let mut attempted = 0u64;
    for source in &sources {
        attempted += 1;
        let mut sink_error = None;
        let mut sink = |e: Event| -> Result<bool> {
            if !matches_event(&e, query.as_deref(), None, None) {
                filtered += 1;
                return Ok(true);
            }
            let is_undated = e.timestamp_utc.is_none();
            if !is_undated && !matches_event(&e, None, from, to) {
                filtered += 1;
                return Ok(true);
            }
            if dated + undated >= max_events {
                events_limited = true;
                return Ok(false);
            }
            let result = (|| -> Result<()> {
                if is_undated {
                    serde_json::to_writer(&mut undated_out, &e)?;
                    undated_out.write_all(b"\n")?;
                    undated += 1;
                } else {
                    sorter.push(e)?;
                    dated += 1;
                }
                Ok(())
            })();
            if let Err(e) = result {
                sink_error = Some(format!("{e:#}"));
                return Ok(false);
            }
            Ok(true)
        };
        let r = match scan(workspace, source, max_records, &mut sink) {
            Ok(r) => r,
            Err(e) => {
                let mut r = Report::default();
                r.error(e);
                r
            }
        };
        if let Some(e) = sink_error {
            anyhow::bail!("timeline output failed: {e}")
        }
        complete &= r.complete();
        examined += r.records_examined;
        errors += r.parse_errors;
        warnings += r.warnings;
        details_truncated += r.truncated_details;
        let value = json!({"path":source.path,"format":source.format,"coverage_complete":r.complete(),"report":r});
        if report_preview.len() < 12 {
            report_preview.push(value.clone())
        }
        reports.push(value);
        if events_limited {
            break;
        }
    }
    undated_out.flush()?;
    drop(undated_out);
    sorter.flush()?;
    let runs = compact_runs(sorter.runs, &run_dir)?;
    let csv_path = dir.path().join("timeline.csv");
    let json_path = dir.path().join("timeline.jsonl");
    let mut csv = csv::Writer::from_path(&csv_path)?;
    csv.write_record([
        "timestamp_utc",
        "source_path",
        "artifact",
        "locator",
        "time_kind",
        "timestamp_original",
        "details_json",
        "detail_truncated",
    ])?;
    let mut jsonl = BufWriter::new(File::create(&json_path)?);
    let mut analysis = analyze.then(super::analysis::Analysis::default);
    let exported = merge(&runs, |e| {
        if let Some(report) = &mut analysis {
            report.observe(&e);
        }
        let timestamp = utc_string(e.timestamp_utc.context("missing sort timestamp")?);
        csv.write_record([
            timestamp,
            safe_cell(&e.source_path),
            e.artifact.clone(),
            safe_cell(&e.locator),
            e.time_kind.clone(),
            safe_cell(&e.timestamp_original),
            safe_cell(&e.fields.to_string()),
            e.detail_truncated.to_string(),
        ])?;
        serde_json::to_writer(&mut jsonl, &e)?;
        jsonl.write_all(b"\n")?;
        Ok(())
    })?;
    ensure!(exported == dated, "timeline export count mismatch");
    csv.flush()?;
    jsonl.flush()?;
    drop(csv);
    drop(jsonl);
    fs::remove_dir_all(&run_dir)?;
    let hash_csv = hash(&csv_path)?;
    let hash_json = hash(&json_path)?;
    let hash_undated = hash(&undated_path)?;
    complete &= !events_limited && attempted == sources.len() as u64 && undated == 0;
    let summary = json!({"files_selected":sources.len(),"files_attempted":attempted,"files_skipped":skipped,"discovery_limited":discovery_limited,"event_limit_reached":events_limited,"records_examined":examined,"dated_exported":dated,"undated_exported":undated,"filtered":filtered,"parse_errors":errors,"warnings":warnings,"truncated_details":details_truncated,"coverage_complete":complete,"from":from,"to":to,"query":query,"max_files":max_files,"max_records_per_file":max_records,"max_events":max_events,"csv_sha256":hash_csv,"jsonl_sha256":hash_json,"undated_sha256":hash_undated});
    let manifest = dir.path().join("coverage.json");
    let mut manifest_writer = BufWriter::new(File::create(manifest)?);
    serde_json::to_writer_pretty(
        &mut manifest_writer,
        &json!({"summary":summary,"discovery_diagnostics":discovery_errors,"sources":reports,"note":"CSV formula-looking cells are prefixed with apostrophe; use JSONL for authoritative exact string fields. Undated rows are retained separately, even with date filters. Evidence was read-only; parser coverage is not proof of acquisition completeness."}),
    )?;
    manifest_writer.flush()?;
    drop(manifest_writer);
    let findings = analysis
        .map(|report| report.finish(dir.path(), &summary))
        .transpose()?;
    let kept = dir.keep();
    let csv_path = kept.join("timeline.csv");
    let json_path = kept.join("timeline.jsonl");
    let undated_path = kept.join("undated.jsonl");
    if let Some(findings) = findings {
        return Ok(json!({
            "ok":dated+undated>0,
            "summary":summary,
            "coverage_complete":complete,
            "analysis":findings,
            "outputs":{"directory":kept,"report":kept.join("analysis.txt"),
            "analysis":kept.join("analysis.json"),"csv":csv_path,"jsonl":json_path,
            "undated":undated_path,"coverage":kept.join("coverage.json")},
            "discovery_diagnostics":discovery_errors.iter().take(3).collect::<Vec<_>>()
        }));
    }
    Ok(
        json!({"ok":dated+undated>0||complete,"summary":summary,"coverage_complete":complete,"outputs":{"csv":csv_path,"jsonl":json_path,"undated":undated_path,"coverage":kept.join("coverage.json")},"source_previews":report_preview,"discovery_diagnostics":discovery_errors,"note":"Use coverage.json for complete source diagnostics. JSONL preserves raw evidence fields; undated events are not assigned invented time."}),
    )
}
