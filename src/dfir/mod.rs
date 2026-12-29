//! Offline forensic artifact adapters and UTC timeline export. Source files are
//! opened read-only; generated reports belong in the harness state directory.
mod analysis;
pub(crate) mod disk;
pub use disk::configure as configure_kdft;
mod ntfs;
mod timeline;
use crate::tools::Workspace;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use flate2::read::MultiGzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::Path,
    sync::OnceLock,
};

const MAX_HIVE: u64 = 256 * 1024 * 1024;
const MAX_INPUT: u64 = 8 * 1024 * 1024 * 1024;
const MAX_CSV: u64 = 256 * 1024 * 1024;
const MAX_ROW: usize = 64 * 1024;
const MAX_DETAIL: usize = 32 * 1024;
const MAX_SCAN: u64 = 20_000_000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Auto,
    Evtx,
    Registry,
    Mft,
    Usn,
    Csv,
    Jsonl,
    Text,
}
impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Evtx => "evtx",
            Self::Registry => "registry",
            Self::Mft => "mft",
            Self::Usn => "usn",
            Self::Csv => "csv",
            Self::Jsonl => "jsonl",
            Self::Text => "text",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Source {
    pub path: String,
    pub format: Format,
    pub timestamp_field: Option<String>,
    pub timestamp_format: Option<String>,
    pub utc_offset: Option<String>,
    pub year: Option<i32>,
    pub record_size: Option<usize>,
    pub sector_size: Option<usize>,
    pub start_offset: Option<u64>,
    pub transaction_logs: Vec<String>,
    pub recover_deleted: bool,
}
impl Default for Source {
    fn default() -> Self {
        Self {
            path: String::new(),
            format: Format::Auto,
            timestamp_field: None,
            timestamp_format: None,
            utc_offset: None,
            year: None,
            record_size: None,
            sector_size: None,
            start_offset: None,
            transaction_logs: vec![],
            recover_deleted: false,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub timestamp_utc: Option<DateTime<Utc>>,
    pub timestamp_original: String,
    pub time_kind: String,
    pub source_path: String,
    pub artifact: String,
    pub locator: String,
    pub fields: Value,
    pub detail_truncated: bool,
}
impl Event {
    fn new(
        source: &Source,
        kind: &str,
        locator: impl Into<String>,
        time: Option<DateTime<Utc>>,
        raw: impl Into<String>,
        fields: Value,
    ) -> Self {
        let (fields, truncated) = bounded_detail(fields);
        Self {
            timestamp_utc: time,
            timestamp_original: raw.into(),
            time_kind: kind.into(),
            source_path: source.path.clone(),
            artifact: source.format.name().into(),
            locator: locator.into(),
            fields,
            detail_truncated: truncated,
        }
    }
}
fn bounded_detail(fields: Value) -> (Value, bool) {
    let raw = fields.to_string();
    if raw.len() <= MAX_DETAIL {
        return (fields, false);
    }
    let mut end = MAX_DETAIL / 2;
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    (
        json!({"preview":&raw[..end],"original_json_bytes":raw.len(),"truncated":true}),
        true,
    )
}
#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub records_examined: u64,
    pub events_emitted: u64,
    pub parse_errors: u64,
    pub warnings: u64,
    pub zero_padding_bytes: u64,
    pub undated_events: u64,
    pub truncated_details: u64,
    pub limit_reached: bool,
    pub eof: bool,
    pub diagnostics: Vec<String>,
}
impl Report {
    fn error(&mut self, msg: impl ToString) {
        self.parse_errors += 1;
        self.note(msg);
    }
    fn warn(&mut self, msg: impl ToString) {
        self.warnings += 1;
        self.note(msg);
    }
    fn note(&mut self, msg: impl ToString) {
        if self.diagnostics.len() < 20 {
            self.diagnostics
                .push(msg.to_string().chars().take(400).collect());
        }
    }
    pub fn complete(&self) -> bool {
        self.eof
            && !self.limit_reached
            && self.parse_errors == 0
            && self.warnings == 0
            && self.truncated_details == 0
    }
    fn take_record(&mut self, max: u64) -> bool {
        if self.records_examined >= max {
            self.limit_reached = true;
            false
        } else {
            self.records_examined += 1;
            true
        }
    }
    fn emit(&mut self, event: Event, sink: &mut dyn FnMut(Event) -> Result<bool>) -> Result<bool> {
        self.events_emitted += 1;
        if event.timestamp_utc.is_none() {
            self.undated_events += 1;
        }
        if event.detail_truncated {
            self.truncated_details += 1;
        }
        let more = sink(event)?;
        if !more {
            self.limit_reached = true;
        }
        Ok(more)
    }
}
fn utc_string(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}
pub fn filetime(raw: u64) -> Option<DateTime<Utc>> {
    if raw == 0 || raw == u64::MAX {
        return None;
    }
    let ticks = i128::from(raw) - 116_444_736_000_000_000i128;
    let sec = i64::try_from(ticks.div_euclid(10_000_000)).ok()?;
    let ns = (ticks.rem_euclid(10_000_000) * 100) as u32;
    DateTime::from_timestamp(sec, ns)
}
fn fixed_offset(value: &str) -> Result<FixedOffset> {
    if value.eq_ignore_ascii_case("utc") || value == "Z" {
        return Ok(FixedOffset::east_opt(0).unwrap());
    }
    let b = value.as_bytes();
    ensure!(
        b.len() == 6
            && matches!(b[0], b'+' | b'-')
            && b[3] == b':'
            && b[1..3].iter().all(u8::is_ascii_digit)
            && b[4..6].iter().all(u8::is_ascii_digit),
        "offset must be UTC or ±HH:MM"
    );
    let h: i32 = value[1..3].parse()?;
    let m: i32 = value[4..].parse()?;
    ensure!(h <= 23 && m < 60, "invalid offset");
    let v = (h * 3600 + m * 60) * if b[0] == b'-' { -1 } else { 1 };
    FixedOffset::east_opt(v).context("invalid offset")
}
fn parse_time(
    raw: &str,
    format: Option<&str>,
    offset: Option<&str>,
    year: Option<i32>,
) -> Result<DateTime<Utc>> {
    let text = raw.trim();
    let f = format.unwrap_or("auto");
    match f {
        "filetime" => return filetime(text.parse()?).context("zero, sentinel or invalid FILETIME"),
        "unix_s" | "unix_ms" | "unix_us" | "unix_ns" => {
            let val: i128 = text.parse()?;
            let divisor = match f {
                "unix_s" => 1,
                "unix_ms" => 1000,
                "unix_us" => 1_000_000,
                _ => 1_000_000_000,
            };
            let sec = i64::try_from(val.div_euclid(divisor))?;
            let ns = (val.rem_euclid(divisor) * (1_000_000_000 / divisor)) as u32;
            return DateTime::from_timestamp(sec, ns).context("epoch value out of range");
        }
        "syslog" => {
            let y = year.context("syslog requires explicit year")?;
            let tz = fixed_offset(offset.context("syslog requires explicit UTC offset")?)?;
            let dt = NaiveDateTime::parse_from_str(&format!("{y} {text}"), "%Y %b %e %H:%M:%S")?;
            return Ok(tz
                .from_local_datetime(&dt)
                .single()
                .context("invalid local timestamp")?
                .with_timezone(&Utc));
        }
        "auto" | "iso8601" => {}
        _ => bail!("unsupported timestamp format: {f}"),
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Ok(dt.with_timezone(&Utc));
    }
    for pat in [
        "%d/%b/%Y:%H:%M:%S %z",
        "%Y-%m-%d %H:%M:%S%.f %:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(text, pat) {
            return Ok(dt.with_timezone(&Utc));
        }
    }
    if let Some(offset) = offset {
        let tz = fixed_offset(offset)?;
        for pat in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"] {
            if let Ok(dt) = NaiveDateTime::parse_from_str(text, pat) {
                return Ok(tz
                    .from_local_datetime(&dt)
                    .single()
                    .context("invalid local timestamp")?
                    .with_timezone(&Utc));
            }
        }
    }
    bail!("unrecognized timestamp or no explicit timezone; numeric units must be specified")
}
fn event_from_time(
    source: &Source,
    kind: &str,
    locator: impl Into<String>,
    raw: &str,
    fields: Value,
    report: &mut Report,
) -> Event {
    let time = match parse_time(
        raw,
        source.timestamp_format.as_deref(),
        source.utc_offset.as_deref(),
        source.year,
    ) {
        Ok(t) => Some(t),
        Err(e) => {
            report.warn(format!("timestamp {raw:?}: {e}"));
            None
        }
    };
    Event::new(source, kind, locator, time, raw, fields)
}
fn infer(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    if name.ends_with(".evtx") {
        Some(Format::Evtx)
    } else if matches!(
        name,
        "system" | "software" | "sam" | "security" | "default" | "ntuser.dat" | "usrclass.dat"
    ) || name.ends_with(".hive")
    {
        Some(Format::Registry)
    } else if matches!(name, "$mft" | "mft" | "mft.bin") {
        Some(Format::Mft)
    } else if matches!(name, "$j" | "$usnjrnl" | "usnjrnl" | "usn.bin") || name.ends_with(".usn") {
        Some(Format::Usn)
    } else if name.ends_with(".csv") {
        Some(Format::Csv)
    } else if name.ends_with(".jsonl") || name.ends_with(".ndjson") {
        Some(Format::Jsonl)
    } else if name.ends_with(".log")
        || name.ends_with(".txt")
        || matches!(
            name,
            "syslog" | "messages" | "secure" | "auth" | "access_log" | "error_log"
        )
        || name.rsplit_once('.').is_some_and(|(base, suffix)| {
            (base.ends_with(".log") || matches!(base, "syslog" | "messages" | "secure"))
                && !suffix.is_empty()
                && suffix.bytes().all(|b| b.is_ascii_digit())
        })
    {
        Some(Format::Text)
    } else {
        None
    }
}
fn scan(
    workspace: &Workspace,
    source: &Source,
    max: u64,
    sink: &mut dyn FnMut(Event) -> Result<bool>,
) -> Result<Report> {
    ensure!(
        (1..=MAX_SCAN).contains(&max),
        "max scan records must be 1..{MAX_SCAN}"
    );
    let file = workspace.regular(&source.path)?;
    ensure!(
        !disk::is_disk_image(&file),
        "Use partition_table for disk images"
    );
    let mut source = source.clone();
    if source.format == Format::Auto {
        source.format =
            infer(&file).context("unknown artifact format; specify format explicitly")?;
    }
    let size = fs::metadata(&file)?.len();
    ensure!(size <= MAX_INPUT, "source exceeds 8 GiB safety limit");
    if matches!(
        source.format,
        Format::Evtx | Format::Registry | Format::Mft | Format::Usn
    ) {
        ensure!(
            !file
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("gz")),
            "extract binary artifact before parsing; gzip supported for text/CSV/JSONL only"
        );
    }
    let mut report = Report::default();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match source.format {
        Format::Evtx => scan_evtx(&file, &source, max, &mut report, sink),
        Format::Registry => scan_registry(workspace, &file, &source, max, &mut report, sink),
        Format::Mft => ntfs::mft(&file, &source, max, &mut report, sink),
        Format::Usn => ntfs::usn(&file, &source, max, &mut report, sink),
        Format::Csv | Format::Jsonl | Format::Text => {
            scan_text(&file, &source, max, &mut report, sink)
        }
        Format::Auto => unreachable!(),
    }));
    match result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => report.error(format!("{e:#}")),
        Err(_) => {
            report.error("artifact parser panicked on input; scan stopped; results incomplete")
        }
    }
    Ok(report)
}
fn scan_evtx(
    path: &Path,
    source: &Source,
    max: u64,
    report: &mut Report,
    sink: &mut dyn FnMut(Event) -> Result<bool>,
) -> Result<()> {
    let settings = evtx::ParserSettings::default()
        .num_threads(1)
        .validate_checksums(true)
        .separate_json_attributes(true);
    let mut parser = evtx::EvtxParser::from_path(path)?.with_configuration(settings);
    let size = fs::metadata(path)?.len();
    if size < 4096 || !(size - 4096).is_multiple_of(65536) {
        report.warn("EVTX file contains partial chunk or short header");
    }
    for r in parser.records_json_value() {
        if !report.take_record(max) {
            return Ok(());
        }
        match r {
            Ok(r) => {
                let time = r.timestamp;
                let event = Event::new(
                    source,
                    "evtx_record_header",
                    format!("EventRecordID={}", r.event_record_id),
                    Some(time),
                    utc_string(time),
                    r.data,
                );
                if !report.emit(event, sink)? {
                    return Ok(());
                }
            }
            Err(e) => report.error(format!("EVTX parse: {e}")),
        }
    }
    report.eof = true;
    Ok(())
}
fn scan_registry(
    workspace: &Workspace,
    path: &Path,
    source: &Source,
    max: u64,
    report: &mut Report,
    sink: &mut dyn FnMut(Event) -> Result<bool>,
) -> Result<()> {
    use notatin::{parser::ParserIterator, parser_builder::ParserBuilder};
    let size = fs::metadata(path)?.len();
    ensure!(
        size <= MAX_HIVE,
        "registry hive exceeds 256 MiB safety limit"
    );
    ensure!(
        source.transaction_logs.len() <= 2,
        "at most two explicitly supplied transaction logs"
    );
    let mut total = size;
    let owned_path = path.to_path_buf();
    let mut builder = ParserBuilder::from_path(owned_path);
    builder.recover_deleted(source.recover_deleted);
    for name in &source.transaction_logs {
        let log = workspace.regular(name)?;
        total = total.saturating_add(fs::metadata(&log)?.len());
        ensure!(
            total <= MAX_HIVE,
            "combined hive + logs exceed 256 MiB safety limit"
        );
        builder.with_transaction_log(log);
    }
    let parser = builder.build()?;
    if parser.get_parse_logs().has_logs() {
        report.warn(format!("Registry parser: {}", parser.get_parse_logs()));
    }
    for key in ParserIterator::new(&parser)
        .get_modified_items(source.recover_deleted)
        .iter()
    {
        if !report.take_record(max) {
            return Ok(());
        }
        if key.logs.has_logs() {
            report.warn(format!("Registry key {}: {}", key.path, key.logs));
        }
        let raw = key.detail.last_key_written_date_and_time();
        let mut values = Vec::new();
        let mut omitted = 0u64;
        for value in key.value_iter() {
            if values.len() >= 64 {
                omitted += 1;
                continue;
            }
            let (content, warnings) = value.get_content();
            if let Some(w) = warnings {
                report.warn(format!("Registry value {}: {w}", value.get_pretty_name()));
            }
            let (content, truncated) = bounded_detail(serde_json::to_value(content)?);
            if truncated {
                report.warn("registry value content preview truncated");
            }
            values.push(json!({"name":value.get_pretty_name(),"type":format!("{:?}",value.data_type),"offset":value.file_offset_absolute,"state":format!("{:?}",value.cell_state),"content":content,"truncated":truncated}));
        }
        if omitted > 0 {
            report.warn(format!(
                "{omitted} registry values omitted from key preview"
            ));
        }
        let event = Event::new(
            source,
            "registry_key_last_write",
            format!("offset=0x{:x}", key.file_offset_absolute),
            filetime(raw),
            raw.to_string(),
            json!({"key_path":key.path,"state":format!("{:?}",key.cell_state),"values":values,"values_omitted":omitted,"transaction_logs":source.transaction_logs,"recovery_requested":source.recover_deleted}),
        );
        if !report.emit(event, sink)? {
            return Ok(());
        }
    }
    report.eof = true;
    Ok(())
}
fn reader(path: &Path) -> Result<Box<dyn Read>> {
    let f = File::open(path)?;
    Ok(
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("gz"))
        {
            Box::new(MultiGzDecoder::new(f))
        } else {
            Box::new(f)
        },
    )
}
fn capped_line(r: &mut impl BufRead, buf: &mut Vec<u8>) -> Result<(usize, bool)> {
    buf.clear();
    let mut total = 0usize;
    let mut long = false;
    loop {
        let available = r.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let end = available
            .iter()
            .position(|&b| b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(available.len());
        let take = end.min(MAX_ROW.saturating_sub(buf.len()));
        buf.extend_from_slice(&available[..take]);
        long |= take < end;
        let done = available[end - 1] == b'\n';
        r.consume(end);
        total += end;
        if done {
            break;
        }
    }
    Ok((total, long))
}
fn extract_timestamp(line: &str, source: &Source) -> Option<String> {
    // Explicit, anchored formats or a bracketed Apache/Nginx timestamp. Never infer year or zone.
    static ISO: OnceLock<regex::Regex> = OnceLock::new();
    let re=ISO.get_or_init(|| regex::Regex::new(r"^\s*(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2}| [+-]\d{2}:?\d{2})?)").expect("fixed ISO pattern"));
    if let Some(c) = re.captures(line) {
        return Some(c[1].to_owned());
    }
    static ACCESS: OnceLock<regex::Regex> = OnceLock::new();
    let re = ACCESS.get_or_init(|| {
        regex::Regex::new(r"\[(\d{1,2}/[A-Za-z]{3}/\d{4}:\d{2}:\d{2}:\d{2} [+-]\d{4})\]")
            .expect("fixed access timestamp pattern")
    });
    if let Some(c) = re.captures(line) {
        return Some(c[1].to_owned());
    }
    if source.timestamp_format.as_deref() == Some("syslog") {
        static SYSLOG: OnceLock<regex::Regex> = OnceLock::new();
        let re = SYSLOG.get_or_init(|| {
            regex::Regex::new(r"^([A-Za-z]{3}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2})")
                .expect("fixed syslog pattern")
        });
        if let Some(c) = re.captures(line) {
            return Some(c[1].to_owned());
        }
    }
    None
}
fn timestamp_key<'a>(
    keys: impl Iterator<Item = &'a str>,
    explicit: Option<&str>,
) -> Result<String> {
    let keys: Vec<_> = keys.collect();
    if let Some(k) = explicit {
        ensure!(keys.contains(&k), "timestamp field {k:?} absent");
        return Ok(k.into());
    }
    let selected: Vec<_> = keys
        .into_iter()
        .filter(|k| {
            matches!(
                *k,
                "timestamp"
                    | "timestamp_utc"
                    | "@timestamp"
                    | "TimeGenerated"
                    | "TimeCreated"
                    | "time"
            )
        })
        .collect();
    ensure!(
        selected.len() == 1,
        "expected exactly one recognized timestamp field; supply timestamp_field"
    );
    Ok(selected[0].into())
}
fn scan_text(
    path: &Path,
    source: &Source,
    max: u64,
    report: &mut Report,
    sink: &mut dyn FnMut(Event) -> Result<bool>,
) -> Result<()> {
    if source.format == Format::Csv {
        ensure!(
            fs::metadata(path)?.len() <= MAX_CSV,
            "CSV exceeds 256 MiB safety limit; split into complete CSV records"
        );
        let input = reader(path)?.take(MAX_CSV + 1);
        // CSV parser handles quoting, embedded newlines and delimiters; cap each logical record before retaining fields.
        let mut csv = csv::ReaderBuilder::new().flexible(false).from_reader(input);
        let headers = csv.headers()?.clone();
        ensure!(
            headers.iter().map(str::len).sum::<usize>() <= MAX_ROW && headers.len() <= 4096,
            "CSV header exceeds safety limits"
        );
        let key = timestamp_key(headers.iter(), source.timestamp_field.as_deref())?;
        let index = headers
            .iter()
            .position(|v| v == key)
            .context("timestamp column not found")?;
        for (i, row) in csv.records().enumerate() {
            if !report.take_record(max) {
                return Ok(());
            }
            match row {
                Ok(row) => {
                    let pos = row.position();
                    let line = pos.map(|p| p.line()).unwrap_or(i as u64 + 2);
                    if pos.is_some_and(|p| p.byte() >= MAX_CSV) {
                        report.warn("CSV decompressed input limit reached");
                        break;
                    }
                    let bytes: usize = row.iter().map(str::len).sum();
                    if bytes > MAX_ROW {
                        report.error(format!("CSV record at line {line} too large"));
                        continue;
                    }
                    let raw = row.get(index).unwrap_or("");
                    let fields = json!({"columns":headers.iter().collect::<Vec<_>>(),"values":row.iter().collect::<Vec<_>>()});
                    let ev = event_from_time(
                        source,
                        "csv_timestamp",
                        format!("line={line};record={}", i + 1),
                        raw,
                        fields,
                        report,
                    );
                    if !report.emit(ev, sink)? {
                        return Ok(());
                    }
                }
                Err(e) => report.error(format!("CSV: {e}")),
            }
        }
        if csv.position().byte() >= MAX_CSV {
            report.warn("CSV decompressed 256 MiB limit reached; last record may be partial");
            return Ok(());
        }
        report.eof = true;
        return Ok(());
    }
    let mut input = BufReader::new(reader(path)?.take(MAX_INPUT + 1));
    let mut buf = Vec::new();
    let mut offset = 0u64;
    let mut line = 0u64;
    loop {
        let (n, long) = capped_line(&mut input, &mut buf)?;
        if n == 0 {
            report.eof = true;
            break;
        }
        if !report.take_record(max) {
            break;
        }
        line += 1;
        let at = offset;
        offset += n as u64;
        if offset > MAX_INPUT {
            report.warn("decompressed input byte limit reached");
            break;
        }
        if long {
            report.error(format!("line {line} exceeds 64 KiB"));
            continue;
        }
        let text = match std::str::from_utf8(&buf) {
            Ok(s) => s.trim_end_matches(['\r', '\n']),
            Err(_) => {
                report.error(format!("line {line}: invalid UTF-8"));
                continue;
            }
        };
        let locator = format!("line={line};decompressed_byte_offset={at}");
        let ev = if source.format == Format::Jsonl {
            let value: Value = match serde_json::from_str(text) {
                Ok(v) => v,
                Err(e) => {
                    report.error(format!("line {line}: {e}"));
                    continue;
                }
            };
            let Some(obj) = value.as_object() else {
                report.error(format!("line {line}: JSON object required"));
                continue;
            };
            let key = match timestamp_key(
                obj.keys().map(String::as_str),
                source.timestamp_field.as_deref(),
            ) {
                Ok(k) => k,
                Err(e) => {
                    report.warn(format!("line {line}: {e}"));
                    if !report.emit(
                        Event::new(source, "jsonl_timestamp", locator, None, "", value),
                        sink,
                    )? {
                        break;
                    }
                    continue;
                }
            };
            let raw = match &value[&key] {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            event_from_time(source, "jsonl_timestamp", locator, &raw, value, report)
        } else {
            let raw = extract_timestamp(text, source).unwrap_or_default();
            event_from_time(
                source,
                "text_timestamp",
                locator,
                &raw,
                json!({"line":text}),
                report,
            )
        };
        if !report.emit(ev, sink)? {
            break;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewArgs {
    source: Source,
    limit: Option<usize>,
    start_event: Option<u64>,
    max_scan_records: Option<u64>,
    query: Option<String>,
    from: Option<String>,
    to: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimeArgs {
    value: String,
    format: Option<String>,
    utc_offset: Option<String>,
    year: Option<i32>,
}
type TimeBounds = (Option<DateTime<Utc>>, Option<DateTime<Utc>>);
fn bounds(from: Option<&str>, to: Option<&str>) -> Result<TimeBounds> {
    let a = from
        .map(|s| parse_time(s, Some("iso8601"), None, None))
        .transpose()?;
    let b = to
        .map(|s| parse_time(s, Some("iso8601"), None, None))
        .transpose()?;
    ensure!(!matches!((a,b),(Some(a),Some(b)) if a>b), "from exceeds to");
    Ok((a, b))
}
fn matches_event(
    e: &Event,
    query: Option<&str>,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
) -> bool {
    if from.is_some() || to.is_some() {
        let Some(t) = e.timestamp_utc else {
            return false;
        };
        if from.is_some_and(|v| t < v) || to.is_some_and(|v| t > v) {
            return false;
        }
    }
    query.is_none_or(|q| {
        serde_json::to_string(e)
            .unwrap_or_default()
            .to_lowercase()
            .contains(q)
    })
}
fn preview(workspace: &Workspace, name: &str, v: &Value) -> Result<Value> {
    let mut a: PreviewArgs = serde_json::from_value(v.clone())?;
    a.source.format = match name {
        "parse_evtx" => Format::Evtx,
        "parse_registry" => Format::Registry,
        "parse_mft" => Format::Mft,
        "parse_usn" => Format::Usn,
        _ => a.source.format,
    };
    let limit = a.limit.unwrap_or(40);
    let start = a.start_event.unwrap_or(1);
    ensure!(
        (1..=100).contains(&limit) && start >= 1,
        "limit 1..100 and start_event >=1"
    );
    let (from, to) = bounds(a.from.as_deref(), a.to.as_deref())?;
    let query = a.query.map(|q| q.to_lowercase());
    ensure!(
        query.as_ref().is_none_or(|s| s.len() <= 4096),
        "query too long"
    );
    let mut matched = 0u64;
    let mut rows = Vec::new();
    let mut bytes = 0usize;
    let mut output_limited = false;
    let r = scan(
        workspace,
        &a.source,
        a.max_scan_records.unwrap_or(100_000),
        &mut |e| {
            if matches_event(&e, query.as_deref(), from, to) {
                matched += 1;
                if matched >= start && rows.len() < limit {
                    let n = serde_json::to_vec(&e)?.len();
                    if bytes + n < 180 * 1024 && !output_limited {
                        rows.push(e);
                        bytes += n
                    } else {
                        output_limited = true;
                    }
                }
            }
            Ok(true)
        },
    )?;
    let next = start.saturating_add(rows.len() as u64);
    Ok(
        json!({"ok":r.parse_errors==0||r.events_emitted>0,"coverage_complete":r.complete(),"timestamp_coverage_complete":r.complete()&&r.undated_events==0,"report":r,"matching_events":matched,"start_event":start,"returned":rows.len(),"next_start_event":if next<=matched&&next>start{Some(next)}else{None},"preview_truncated":output_limited||next<=matched,"events":rows,"note":"Source locator and original timestamp retained. Unknown timestamps are not guessed. See coverage and parser limits."}),
    )
}
fn func(name: &str, desc: &str, properties: Value, required: Value) -> Value {
    json!({"type":"function","function":{"name":name,"description":desc,"parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}})
}
fn source_schema() -> Value {
    json!({"type":"object","required":["path"],"additionalProperties":false,"properties":{"path":{"type":"string","description":"Workspace-relative file or timeline directory"},"format":{"type":"string","enum":["auto","evtx","registry","mft","usn","csv","jsonl","text"]},"timestamp_field":{"type":"string"},"timestamp_format":{"type":"string","enum":["auto","iso8601","unix_s","unix_ms","unix_us","unix_ns","filetime","syslog"]},"utc_offset":{"type":"string","description":"Explicit source UTC offset, e.g. +02:00; never guessed"},"year":{"type":"integer"},"record_size":{"type":"integer"},"sector_size":{"type":"integer"},"start_offset":{"type":"integer"},"transaction_logs":{"type":"array","items":{"type":"string"}},"recover_deleted":{"type":"boolean"}}})
}
pub fn definitions() -> Vec<Value> {
    let mut defs = Vec::new();
    defs.push(func("read_disk","Read a bounded byte window from a flat RAW/DD/IMG disk image without modifying evidence. Returns exact hex, printable ASCII and SHA-256. E01 logical reads require a trusted forensic reader.",json!({"path":{"type":"string"},"offset":{"type":"integer","minimum":0},"length":{"type":"integer","minimum":1,"maximum":65536}}),json!(["path"])));
    for (n, d) in [
        (
            "parse_evtx",
            "Decode offline EVTX records to structured JSON",
        ),
        (
            "parse_registry",
            "Parse offline registry keys and values, with explicit transaction logs and optional recovery",
        ),
        (
            "parse_mft",
            "Parse extracted NTFS MFT SI and FN timestamps, filenames and references",
        ),
        (
            "parse_usn",
            "Parse extracted NTFS USN journal V2/V3/V4 records",
        ),
        (
            "parse_log",
            "Parse CSV, JSONL or text/gzip logs with explicit timestamp formats",
        ),
    ] {
        defs.push(func(n,d,json!({"source":source_schema(),"limit":{"type":"integer"},"start_event":{"type":"integer"},"max_scan_records":{"type":"integer"},"query":{"type":"string"},"from":{"type":"string","description":"RFC3339 inclusive lower bound"},"to":{"type":"string","description":"RFC3339 inclusive upper bound"}}),json!(["source"])))
    }
    defs.push(func("normalize_timestamp","Normalize an explicit timestamp to UTC; never infer a missing zone or epoch unit",json!({"value":{"type":"string"},"format":{"type":"string"},"utc_offset":{"type":"string"},"year":{"type":"integer"}}),json!(["value"])));
    defs.push(func("build_timeline","Parse and sort multiple artifacts into UTC CSV and JSONL in private session outputs outside evidence; undated events counted separately",json!({"sources":{"type":"array","items":source_schema()},"from":{"type":"string"},"to":{"type":"string"},"query":{"type":"string"},"max_files":{"type":"integer"},"max_records_per_file":{"type":"integer"},"max_events":{"type":"integer"}}),json!(["sources"])));
    let mut analysis = defs.last().expect("timeline definition").clone();
    analysis["function"]["name"] = json!("analyze_logs");
    analysis["function"]["description"] = json!(
        "Build a UTC timeline and cross-source evidence report from raw logs. Supply sources, e.g. [{\"path\":\".\"}]. Report incomplete coverage and verify leads at their source locators."
    );
    defs.push(analysis);
    defs
}
pub fn handles(name: &str) -> bool {
    matches!(
        name,
        "read_disk"
            | "parse_evtx"
            | "parse_registry"
            | "parse_mft"
            | "parse_usn"
            | "parse_log"
            | "normalize_timestamp"
            | "analyze_logs"
            | "build_timeline"
    )
}
pub fn execute(
    workspace: &Workspace,
    name: &str,
    args: &Value,
    output: Option<&Path>,
) -> Result<Value> {
    match name {
        "read_disk" => disk::read_disk(workspace, args),
        "normalize_timestamp" => {
            let a: TimeArgs = serde_json::from_value(args.clone())?;
            let t = parse_time(
                &a.value,
                a.format.as_deref(),
                a.utc_offset.as_deref(),
                a.year,
            )?;
            Ok(
                json!({"ok":true,"original":a.value,"timestamp_utc":utc_string(t),"format":a.format,"source_utc_offset":a.utc_offset,"year":a.year}),
            )
        }
        "analyze_logs" | "build_timeline" => timeline::build(
            name == "analyze_logs",
            workspace,
            args,
            output.context(
                "timeline requires private output directory; run in DFIR session or direct tool",
            )?,
        ),
        _ => preview(workspace, name, args),
    }
}
