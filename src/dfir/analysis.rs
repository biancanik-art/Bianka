//! Deterministic leads over dated records, independent of model availability.
use super::{Event, utc_string};
use anyhow::Result;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufWriter, Write},
    net::IpAddr,
    path::Path,
    sync::OnceLock,
};

const MAX_KEYS: usize = 50_000;
const MAX_LEADS: usize = 100;

#[derive(Default)]
pub(super) struct Analysis {
    first: Option<String>,
    last: Option<String>,
    counts: BTreeMap<String, u64>,
    seen: BTreeMap<String, (String, Value, u64, Option<Value>)>,
    signals: BTreeMap<String, (u64, Value)>,
    limited: bool,
    partial: u64,
}

fn entity(keys: &mut BTreeSet<String>, key: &str, value: &str) {
    let v = value.trim();
    if v.is_empty() || v.len() > 128 || matches!(v, "-" | "null" | "unknown") {
        return;
    }
    let kind = match key.to_ascii_lowercase().as_str() {
        "user" | "username" | "userprincipalname" | "targetusername" | "account" => "account",
        "computer" | "hostname" | "host" | "devicename" => "host",
        "ip" | "ipaddress" | "clientip" | "src_ip" | "dst_ip" | "src" | "dst" | "sourceip"
        | "destinationip" | "remoteip" => {
            if let Ok(ip) = v.parse::<IpAddr>() {
                keys.insert(format!("ip={ip}"));
            }
            return;
        }
        _ => return,
    };
    keys.insert(format!("{kind}={v}"));
}

fn extract(value: &Value, keys: &mut BTreeSet<String>) {
    match value {
        Value::Object(obj) => {
            if let (Some(cols), Some(vals)) =
                (value["columns"].as_array(), value["values"].as_array())
            {
                for (col, val) in cols.iter().zip(vals) {
                    if let (Some(k), Some(v)) = (col.as_str(), val.as_str()) {
                        entity(keys, k, v);
                    }
                }
            }
            for (key, field) in obj {
                if let Some(v) = field.as_str() {
                    entity(keys, key, v);
                } else {
                    extract(field, keys);
                }
            }
        }
        Value::Array(values) => {
            for field in values {
                extract(field, keys);
            }
        }
        _ => {}
    }
}

fn reference(e: &Event, timestamp: &str) -> Value {
    json!({"utc":timestamp,"source":e.source_path,"locator":e.locator})
}

impl Analysis {
    pub(super) fn observe(&mut self, e: &Event) {
        let Some(time) = e.timestamp_utc else { return };
        let timestamp = utc_string(time);
        self.first.get_or_insert_with(|| timestamp.clone());
        self.last = Some(timestamp.clone());
        *self.counts.entry(e.artifact.clone()).or_default() += 1;
        if e.detail_truncated {
            self.partial += 1;
            return;
        }
        static KV: OnceLock<Regex> = OnceLock::new();
        static IP: OnceLock<Regex> = OnceLock::new();
        static SIGNAL: OnceLock<Regex> = OnceLock::new();
        let kv = KV.get_or_init(|| Regex::new(r#"(?i)\b(user|username|account|host|hostname|computer|src|dst|ip|src_ip|dst_ip)=["']?([^\s"',;]+)"#).expect("fixed key pattern"));
        let ip = IP.get_or_init(|| {
            Regex::new(r"\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b").expect("fixed IP pattern")
        });
        let signal = SIGNAL.get_or_init(|| Regex::new(r"(?i)\b(failed password|authentication failed|login failed|invalid user|accepted password|accepted publickey|login succeeded|account locked|account disabled|account created|service installed|audit log cleared)\b").expect("fixed signal pattern"));
        let mut keys = BTreeSet::new();
        let mut labels = BTreeSet::new();
        extract(&e.fields, &mut keys);
        let serialized;
        let text = if let Some(line) = e.fields["line"].as_str() {
            for pair in kv.captures_iter(line) {
                entity(&mut keys, &pair[1], &pair[2]);
            }
            for candidate in ip.find_iter(line) {
                if let Ok(addr) = candidate.as_str().parse::<IpAddr>() {
                    keys.insert(format!("ip={addr}"));
                }
            }
            line
        } else {
            serialized = e.fields.to_string();
            &serialized
        };
        for hit in signal.find_iter(text) {
            labels.insert(hit.as_str().to_ascii_lowercase());
        }
        if e.artifact == "evtx" {
            let system = &e.fields["Event"]["System"];
            let id = &system["EventID"];
            let id = id.get("#text").unwrap_or(id).to_string();
            if system["Channel"] == "Security"
                && matches!(
                    id.trim_matches('"'),
                    "4624" | "4625" | "4720" | "4740" | "1102" | "4697"
                )
            {
                labels.insert(format!("Security Event ID {}", id.trim_matches('"')));
            }
        }
        for label in labels {
            let entry = self
                .signals
                .entry(label)
                .or_insert_with(|| (0, reference(e, &timestamp)));
            entry.0 += 1;
        }
        for key in keys {
            if self.seen.len() >= MAX_KEYS && !self.seen.contains_key(&key) {
                self.limited = true;
                continue;
            }
            let entry = self
                .seen
                .entry(key)
                .or_insert_with(|| (e.source_path.clone(), reference(e, &timestamp), 0, None));
            entry.2 += 1;
            if entry.0 != e.source_path && entry.3.is_none() {
                entry.3 = Some(reference(e, &timestamp));
            }
        }
    }

    pub(super) fn finish(self, dir: &Path, summary: &Value) -> Result<Value> {
        let mut shared: Vec<_> = self
            .seen
            .into_iter()
            .filter(|(_, row)| row.3.is_some())
            .collect();
        shared.sort_by_key(|(_, row)| std::cmp::Reverse(row.2));
        let leads: Vec<_> = shared.iter().take(MAX_LEADS).map(|(key, (_, first, count, other))| {
            json!({"key":key,"events":count,"first":first,"first_other_source":other})
        }).collect();
        let signals: Vec<_> = self
            .signals
            .into_iter()
            .map(|(label, (count, sample))| json!({"pattern":label,"events":count,"first":sample}))
            .collect();
        let mut result = json!({
            "first_utc":self.first,"last_utc":self.last,"dated_by_artifact":self.counts,
            "shared_keys_found":shared.len(),"key_limit_reached":self.limited,
            "truncated_events_excluded":self.partial,
            "signals":signals,"cross_source":leads,
            "scope":"Dated, filtered records only. Literal patterns and shared values are leads. A shared IP, host or account does not prove common identity, causation or compromise. IPv4 text can include version strings."
        });
        let mut out = BufWriter::new(File::create(dir.join("analysis.txt"))?);
        writeln!(out, "DFIR evidence review (UTC)\n")?;
        writeln!(
            out,
            "Window: {} to {}",
            result["first_utc"], result["last_utc"]
        )?;
        writeln!(
            out,
            "Files attempted: {} | skipped: {} | records examined: {}",
            summary["files_attempted"], summary["files_skipped"], summary["records_examined"]
        )?;
        writeln!(
            out,
            "Dated: {} | undated: {} | filtered: {} | parse errors: {} | warnings: {}",
            summary["dated_exported"],
            summary["undated_exported"],
            summary["filtered"],
            summary["parse_errors"],
            summary["warnings"]
        )?;
        writeln!(
            out,
            "Timeline coverage complete: {}. See coverage.json for individual sources.",
            summary["coverage_complete"]
        )?;
        writeln!(out, "{}\n", result["scope"])?;
        writeln!(out, "Patterns with first supporting record")?;
        for item in &signals {
            writeln!(
                out,
                "{} x {} at {}",
                item["events"], item["pattern"], item["first"]
            )?;
        }
        writeln!(
            out,
            "\nCross-source matches: {} of {} tracked matches shown. Key limit reached: {}.",
            leads.len(),
            shared.len(),
            self.limited
        )?;
        for item in &leads {
            writeln!(
                out,
                "{} ({} events)\n  {}\n  {}",
                item["key"], item["events"], item["first"], item["first_other_source"]
            )?;
        }
        writeln!(
            out,
            "\nReview original records at each locator. Check timestamp provenance and duplicates across exports. Resolve skipped files and undated records before drawing conclusions."
        )?;
        out.flush()?;
        let mut file = BufWriter::new(File::create(dir.join("analysis.json"))?);
        serde_json::to_writer_pretty(&mut file, &json!({"summary":summary,"analysis":result}))?;
        file.flush()?;
        result["cross_source"] = json!(leads.iter().take(5).collect::<Vec<_>>());
        result["signals"] = json!(signals.iter().take(8).collect::<Vec<_>>());
        result["preview_only"] = json!(true);
        Ok(result)
    }
}
