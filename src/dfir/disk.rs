//! Bounded, read-only partition layout using KDFT or operator-configured Sleuth Kit.
use crate::tools::Workspace;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn ewf_number(path: &Path) -> Option<u8> {
    let ext = path.extension()?.to_str()?.as_bytes();
    if ext.len() != 3 || !ext[0].eq_ignore_ascii_case(&b'e') {
        return None;
    }
    let digits = std::str::from_utf8(&ext[1..]).ok()?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

pub(crate) fn is_disk_image(path: &Path) -> bool {
    ewf_number(path).is_some()
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "ex01" | "raw" | "dd" | "img" | "vhd" | "vhdx" | "vmdk" | "aff" | "aff4"
                )
            })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    path: String,
    offset: Option<u64>,
    length: Option<usize>,
}

fn image_files(workspace: &Workspace, path: &str) -> Result<(&'static str, Vec<PathBuf>)> {
    let image = workspace.regular(path)?;
    if let Some(segment) = ewf_number(&image) {
        ensure!(segment == 1, "select the first E01 segment");
        let parent = image.parent().context("missing image parent")?;
        let stem = image.file_stem().context("missing image name")?;
        let mut segments = std::collections::BTreeMap::new();
        for entry in fs::read_dir(parent)? {
            let item = entry?.path();
            let same_stem = item.file_stem() == Some(stem)
                || (cfg!(windows)
                    && item.file_stem().is_some_and(|s| {
                        s.to_string_lossy()
                            .eq_ignore_ascii_case(&stem.to_string_lossy())
                    }));
            if !same_stem {
                continue;
            }
            if let Some(ext) = item.extension().and_then(|e| e.to_str()) {
                let b = ext.as_bytes();
                ensure!(
                    !(b.len() == 3
                        && b[0].eq_ignore_ascii_case(&b'e')
                        && b[1..].iter().all(u8::is_ascii_alphabetic)),
                    "EWF segment names beyond E99 are not supported"
                );
            }
            if let Some(n) = ewf_number(&item) {
                ensure!(n > 0, "invalid EWF segment number");
                let checked = workspace.regular(&workspace.relative(&item))?;
                ensure!(
                    segments.insert(n, checked).is_none(),
                    "duplicate EWF segment number"
                );
            }
        }
        let last = *segments.keys().last().context("missing E01")?;
        ensure!(
            (1..=last).all(|n| segments.contains_key(&n)),
            "missing EWF segment; cannot establish a contiguous image set"
        );
        return Ok(("ewf", segments.into_values().collect()));
    }
    ensure!(
        image
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "raw" | "dd" | "img")),
        "supported inputs are E01..E99 or a single RAW/DD/IMG file"
    );
    Ok(("raw", vec![image]))
}

pub(crate) fn partition_table(workspace: &Workspace, arguments: &Value) -> Result<Value> {
    let args: Args =
        serde_json::from_value(arguments.clone()).context("invalid image arguments")?;
    let (format, files) = image_files(workspace, &args.path)?;
    let sibling =
        std::env::current_exe()?.with_file_name(if cfg!(windows) { "kdft.exe" } else { "kdft" });
    let mmls = std::env::var_os("BIANKA_MMLS");
    let kdft = OVERRIDE
        .read()
        .unwrap()
        .clone()
        .or_else(|| std::env::var_os("BIANKA_KDFT").map(PathBuf::from))
        .or_else(|| (mmls.is_none() && sibling.is_file()).then_some(sibling));
    let use_kdft = kdft.is_some();
    let executable = kdft.or_else(|| mmls.map(PathBuf::from)).context(
        "Install kdft next to Bianka or set BIANKA_KDFT or BIANKA_MMLS to a trusted absolute path",
    )?;
    ensure!(executable.is_absolute(), "parser path must be absolute");
    let executable = executable.canonicalize()?;
    ensure!(
        executable.is_file() && !executable.starts_with(workspace.root()),
        "trusted parser must be a regular executable outside evidence workspace"
    );
    let mut command = Command::new(&executable);
    if use_kdft {
        command
            .args(["evidence", "partitions", "--json", "--path"])
            .arg(&files[0]);
    } else {
        command.args(["-i", format]).args(&files);
    }
    command
        .current_dir(executable.parent().context("missing mmls directory")?)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Windows may need the system directory even with a fully qualified program.
    for key in ["SystemRoot", "WINDIR"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let mut child = command.spawn().context("launch partition parser")?;
    let stdout = crate::tasks::collect(child.stdout.take().context("missing stdout")?);
    let stderr = crate::tasks::collect(child.stderr.take().context("missing stderr")?);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if start.elapsed() >= Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let (out, trunc_out) = stdout
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|_| ("output pipe did not close".into(), true));
    let (err, trunc_err) = stderr
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|_| ("error pipe did not close".into(), true));
    let complete = status.is_some_and(|s| s.success()) && !trunc_out && !trunc_err;
    let volumes = if use_kdft && complete {
        let rows: Vec<Value> = serde_json::from_str(&out).context("invalid KDFT JSON")?;
        ensure!(
            !rows.is_empty()
                && rows.iter().all(|v| {
                    v["start_offset"].is_u64()
                        && v["size_bytes"].is_u64()
                        && v["filesystem"].is_string()
                }),
            "missing or invalid KDFT volume records"
        );
        Some(rows)
    } else {
        None
    };
    Ok(json!({
        "ok":complete,
        "parser":if use_kdft {"KDFT"} else {"Sleuth Kit mmls"},
        "volumes":volumes,
        "format":format,
        "image_segments":files.iter().map(|p|workspace.relative(p)).collect::<Vec<_>>(),
        "stdout":if use_kdft {""} else {out.as_str()},
        "stderr":err,
        "exit_code":status.and_then(|s|s.code()),
        "timed_out":status.is_none(),
        "output_truncated":trunc_out || trunc_err,
        "coverage_complete":false,
        "note":"Partition layout only; this does not verify acquisition hashes, complete segment count, or filesystem contents."
    }))
}

/// Return a bounded, exact byte window from a flat RAW/DD/IMG image. EWF is a
/// compressed container and must be decoded by a forensic reader; presenting
/// its container bytes as logical disk sectors would be misleading.
pub(crate) fn read_disk(workspace: &Workspace, arguments: &Value) -> Result<Value> {
    let args: ReadArgs =
        serde_json::from_value(arguments.clone()).context("invalid disk read arguments")?;
    let (format, files) = image_files(workspace, &args.path)?;
    ensure!(
        format == "raw",
        "bounded logical reads currently support RAW/DD/IMG only; use partition_table for E01 or export the required range with a trusted forensic reader"
    );
    let offset = args.offset.unwrap_or(0);
    let length = args.length.unwrap_or(512);
    ensure!((1..=65_536).contains(&length), "length must be 1..65536");
    let path = &files[0];
    let size = fs::metadata(path)?.len();
    ensure!(offset <= size, "offset is beyond end of image");
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut data = vec![0u8; length];
    let mut read = 0usize;
    while read < data.len() {
        let n = file.read(&mut data[read..])?;
        if n == 0 {
            break;
        }
        read += n;
    }
    data.truncate(read);
    let mut hex = String::with_capacity(data.len() * 2);
    let mut ascii = String::with_capacity(data.len());
    for byte in &data {
        use std::fmt::Write as _;
        write!(&mut hex, "{byte:02x}")?;
        ascii.push(if byte.is_ascii_graphic() || *byte == b' ' {
            *byte as char
        } else {
            '.'
        });
    }
    Ok(json!({
        "ok":true,
        "path":workspace.relative(path),
        "format":"raw",
        "image_size":size,
        "offset":offset,
        "requested_length":length,
        "bytes_read":data.len(),
        "end_offset_exclusive":offset.saturating_add(data.len() as u64),
        "hex":hex,
        "ascii":ascii,
        "sha256":format!("{:x}",Sha256::digest(&data)),
        "sector_aligned_512":offset.is_multiple_of(512) && data.len().is_multiple_of(512),
        "eof_reached":offset.saturating_add(data.len() as u64)==size,
        "coverage_complete":data.len()==length,
        "note":"Exact bounded bytes from a flat image; this does not interpret a filesystem or modify evidence."
    }))
}

static OVERRIDE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

pub fn configure(root: &Path, arg: &str) -> Result<PathBuf> {
    let file = if arg.is_empty() {
        let sibling = std::env::current_exe()?.with_file_name(if cfg!(windows) {
            "kdft.exe"
        } else {
            "kdft"
        });
        if sibling.is_file() {
            sibling
        } else {
            crate::tasks::executable("kdft", root)?
        }
    } else {
        PathBuf::from(arg.trim_matches('"'))
    };
    ensure!(file.is_absolute(), "use an absolute KDFT path");
    let file = file.canonicalize()?;
    ensure!(
        file.is_file() && !file.starts_with(root),
        "select a trusted KDFT executable outside the workspace"
    );
    #[cfg(windows)]
    ensure!(
        file.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe")),
        "select kdft.exe"
    );
    *OVERRIDE.write().unwrap() = Some(file.clone());
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_gaps_and_nonfirst_input() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("disk.E01"), b"synthetic").unwrap();
        fs::write(temp.path().join("disk.E03"), b"synthetic").unwrap();
        let workspace = Workspace::new(temp.path(), false).unwrap();
        assert!(image_files(&workspace, "disk.E01").is_err());
        assert!(image_files(&workspace, "disk.E03").is_err());
        fs::write(temp.path().join("disk.E02"), b"synthetic").unwrap();
        assert_eq!(image_files(&workspace, "disk.E01").unwrap().1.len(), 3);
    }

    #[test]
    fn text_reader_refuses_disk_images_but_accepts_acquisition_notes() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("disk.E01"), b"synthetic").unwrap();
        fs::write(temp.path().join("disk.E01.txt"), b"acquisition note").unwrap();
        let workspace = Workspace::new(temp.path(), false).unwrap();
        assert_eq!(
            workspace.execute("read_file", &json!({"path":"disk.E01"}))["ok"],
            false
        );
        assert_eq!(
            workspace.execute("read_file", &json!({"path":"disk.E01.txt"}))["ok"],
            true
        );
    }
}
