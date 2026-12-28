//! Bounded decoding of extracted NTFS FILE records and USN journal records.
//! No volume traversal, unallocated-file carving, or inferred full paths.
use super::{Event, Report, Source, filetime};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};
fn bytes(b: &[u8], o: usize, n: usize) -> Result<&[u8]> {
    b.get(o..o.checked_add(n).context("offset overflow")?)
        .context("truncated field")
}
fn u16le(b: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(bytes(b, o, 2)?.try_into()?))
}
fn u32le(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(bytes(b, o, 4)?.try_into()?))
}
fn u64le(b: &[u8], o: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(bytes(b, o, 8)?.try_into()?))
}
fn i64le(b: &[u8], o: usize) -> Result<i64> {
    Ok(i64::from_le_bytes(bytes(b, o, 8)?.try_into()?))
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn reference(v: u64) -> Value {
    json!({"raw":format!("0x{v:016x}"),"entry":v&0x0000_ffff_ffff_ffff,"sequence":v>>48})
}
fn utf16(raw: &[u8]) -> Result<String> {
    ensure!(raw.len().is_multiple_of(2), "odd UTF-16LE byte count");
    let units: Vec<_> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    String::from_utf16(&units).context("invalid UTF-16LE")
}
fn reason_flags(v: u32) -> Vec<&'static str> {
    [
        (1, "DATA_OVERWRITE"),
        (2, "DATA_EXTEND"),
        (4, "DATA_TRUNCATION"),
        (0x10, "NAMED_DATA_OVERWRITE"),
        (0x20, "NAMED_DATA_EXTEND"),
        (0x40, "NAMED_DATA_TRUNCATION"),
        (0x100, "FILE_CREATE"),
        (0x200, "FILE_DELETE"),
        (0x400, "EA_CHANGE"),
        (0x800, "SECURITY_CHANGE"),
        (0x1000, "RENAME_OLD_NAME"),
        (0x2000, "RENAME_NEW_NAME"),
        (0x4000, "INDEXABLE_CHANGE"),
        (0x8000, "BASIC_INFO_CHANGE"),
        (0x10000, "HARD_LINK_CHANGE"),
        (0x20000, "COMPRESSION_CHANGE"),
        (0x40000, "ENCRYPTION_CHANGE"),
        (0x80000, "OBJECT_ID_CHANGE"),
        (0x100000, "REPARSE_POINT_CHANGE"),
        (0x200000, "STREAM_CHANGE"),
        (0x400000, "TRANSACTED_CHANGE"),
        (0x800000, "INTEGRITY_CHANGE"),
        (0x01000000, "DESIRED_STORAGE_CLASS_CHANGE"),
        (0x80000000, "CLOSE"),
    ]
    .into_iter()
    .filter(|(bit, _)| v & bit != 0)
    .map(|(_, n)| n)
    .collect()
}
fn decode_usn(source: &Source, b: &[u8], offset: u64) -> Result<Event> {
    ensure!(u32le(b, 0)? as usize == b.len(), "record length mismatch");
    let version = u16le(b, 4)?;
    let minor = u16le(b, 6)?;
    ensure!(minor == 0, "unsupported USN minor version {minor}");
    let locator = format!("byte_offset={offset}");
    if version == 4 {
        ensure!(b.len() >= 64, "short USN V4 record");
        let count = u16le(b, 60)? as usize;
        let extent_size = u16le(b, 62)? as usize;
        ensure!(count == 0 || extent_size >= 16, "invalid extent size");
        let span = count
            .checked_mul(extent_size)
            .context("extent array overflow")?;
        bytes(b, 64, span)?;
        let mut extents = Vec::new();
        for i in 0..count {
            let off = 64 + i * extent_size;
            extents.push(json!({"offset":i64le(b,off)?,"length":i64le(b,off+8)?}));
        }
        let reason = u32le(b, 48)?;
        return Ok(Event::new(
            source,
            "usn_v4_extent_no_timestamp",
            locator,
            None,
            "",
            json!({"version":4,"file_id_hex":hex(bytes(b,8,16)?),"parent_id_hex":hex(bytes(b,24,16)?),"usn":i64le(b,40)?,"reason_mask":format!("0x{reason:08x}"),"reasons":reason_flags(reason),"source_info":u32le(b,52)?,"remaining_extents":u32le(b,56)?,"extents":extents,"note":"V4 has no timestamp or filename; cannot place this record on a time axis without other evidence"}),
        ));
    }
    let (shift, header, frn, parent) = match version {
        2 => (0, 60, reference(u64le(b, 8)?), reference(u64le(b, 16)?)),
        3 => (
            16,
            76,
            json!({"id_hex":hex(bytes(b,8,16)?)}),
            json!({"id_hex":hex(bytes(b,24,16)?)}),
        ),
        _ => bail!("unsupported USN major version {version}"),
    };
    ensure!(b.len() >= header, "short USN record");
    let len = u16le(b, 56 + shift)? as usize;
    let off = u16le(b, 58 + shift)? as usize;
    ensure!(
        off >= header && off.is_multiple_of(2),
        "invalid filename offset"
    );
    let name = utf16(bytes(b, off, len)?)?;
    let raw = u64le(b, 32 + shift)?;
    let reason = u32le(b, 40 + shift)?;
    Ok(Event::new(
        source,
        "usn_change",
        locator,
        filetime(raw),
        raw.to_string(),
        json!({"version":version,"filename":name,"file_reference":frn,"parent_reference":parent,"usn":i64le(b,24+shift)?,"reason_mask":format!("0x{reason:08x}"),"reasons":reason_flags(reason),"source_info":u32le(b,44+shift)?,"security_id":u32le(b,48+shift)?,"file_attributes":format!("0x{:08x}",u32le(b,52+shift)?)}),
    ))
}
pub(super) fn usn(
    path: &Path,
    source: &Source,
    max: u64,
    report: &mut Report,
    sink: &mut dyn FnMut(Event) -> Result<bool>,
) -> Result<()> {
    let size = fs::metadata(path)?.len();
    let mut reader = BufReader::with_capacity(64 * 1024, File::open(path)?);
    let mut offset = source.start_offset.unwrap_or(0);
    ensure!(
        offset <= size && offset.is_multiple_of(8),
        "USN start_offset must be aligned to 8 bytes and within file"
    );
    if offset > 0 {
        report.warn(format!("explicitly skipped first {offset} bytes"))
    }
    reader.seek(SeekFrom::Start(offset))?;
    while offset < size {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let zero = available
            .as_chunks::<8>()
            .0
            .iter()
            .take_while(|b| b.iter().all(|&x| x == 0))
            .count()
            * 8;
        if zero > 0 {
            reader.consume(zero);
            offset += zero as u64;
            report.zero_padding_bytes += zero as u64;
            continue;
        }
        let mut hdr = [0; 8];
        if size - offset < 8 {
            report.error(format!("partial USN header at {offset}"));
            return Ok(());
        }
        reader.read_exact(&mut hdr)?;
        let length = u32le(&hdr, 0)? as usize;
        if length == 0 && hdr.iter().all(|&b| b == 0) {
            offset += 8;
            report.zero_padding_bytes += 8;
            continue;
        }
        if !report.take_record(max) {
            return Ok(());
        }
        if !(8..=1024 * 1024).contains(&length)
            || !length.is_multiple_of(8)
            || length as u64 > size - offset
        {
            report.error(format!("invalid USN record length {length} at {offset}; stopped instead of guessing alignment"));
            return Ok(());
        }
        let mut b = vec![0; length];
        b[..8].copy_from_slice(&hdr);
        reader.read_exact(&mut b[8..])?;
        match decode_usn(source, &b, offset) {
            Ok(e) => {
                if !report.emit(e, sink)? {
                    return Ok(());
                }
            }
            Err(e) => report.error(format!("USN record at {offset}: {e:#}")),
        }
        offset += length as u64;
    }
    report.eof = offset == size;
    Ok(())
}
fn fixup(record: &mut [u8], sector: Option<usize>) -> Result<usize> {
    let usa = u16le(record, 4)? as usize;
    let count = u16le(record, 6)? as usize;
    ensure!(count >= 2, "invalid update sequence count");
    let sectors = count - 1;
    ensure!(
        record.len().is_multiple_of(sectors),
        "update sequence count does not divide record"
    );
    let sector = sector.unwrap_or(record.len() / sectors);
    ensure!(
        matches!(sector, 512 | 1024 | 2048 | 4096)
            && sector.checked_mul(sectors) == Some(record.len()),
        "invalid sector size or update sequence count"
    );
    ensure!(
        usa >= 8
            && usa
                .checked_add(count * 2)
                .is_some_and(|end| end <= sector - 2),
        "invalid update sequence array bounds"
    );
    let array = bytes(record, usa, count * 2)?.to_vec();
    for i in 1..count {
        let end = i * sector;
        ensure!(
            record[end - 2..end] == array[..2],
            "update sequence mismatch at sector {i}"
        );
        record[end - 2..end].copy_from_slice(&array[2 * i..2 * i + 2]);
    }
    Ok(sector)
}
fn decode_mft(
    source: &Source,
    b: &mut [u8],
    offset: u64,
    index: u64,
) -> Result<(Vec<Event>, bool)> {
    ensure!(bytes(b, 0, 4)? == b"FILE", "not a FILE record");
    let sector = fixup(b, source.sector_size)?;
    let used = u32le(b, 24)? as usize;
    let total = u32le(b, 28)? as usize;
    let mut at = u16le(b, 20)? as usize;
    ensure!(
        total == b.len() && used <= total && at >= 42 && at < used,
        "invalid FILE record bounds"
    );
    let sequence = u16le(b, 16)?;
    let flags = u16le(b, 22)?;
    let base = u64le(b, 32)?;
    let common = json!({"record_index":index,"file_offset":offset,"sequence":sequence,"allocated":flags&1!=0,"directory":flags&2!=0,"hard_links":u16le(b,18)?,"base_reference":reference(base),"lsn":u64le(b,8)?,"valid_fixup":true,"sector_size":sector});
    let mut time_sets: Vec<(&str, usize, [u64; 4], Value)> = Vec::new();
    let mut filenames = Vec::new();
    let mut attribute_list = false;
    let mut stream_meta = Vec::new();
    let mut terminated = false;
    while at + 4 <= used {
        let typ = u32le(b, at)?;
        if typ == 0xffff_ffff {
            terminated = true;
            break;
        }
        let length = u32le(b, at + 4)? as usize;
        ensure!(
            length >= 24
                && length.is_multiple_of(8)
                && at.checked_add(length).is_some_and(|v| v <= used),
            "invalid attribute length at {at}"
        );
        let attr = bytes(b, at, length)?;
        let resident = attr[8] == 0;
        ensure!(attr[8] <= 1, "invalid attribute residency");
        let id = u16le(attr, 14)?;
        let namen = attr[9] as usize;
        let name = if namen > 0 {
            let no = u16le(attr, 10)? as usize;
            ensure!(no >= 16, "invalid attribute name offset");
            utf16(bytes(attr, no, namen * 2)?)?
        } else {
            String::new()
        };
        if typ == 0x20 {
            attribute_list = true;
        }
        if resident {
            let size = u32le(attr, 16)? as usize;
            let off = u16le(attr, 20)? as usize;
            ensure!(off >= 24, "invalid resident value offset");
            let data = bytes(attr, off, size)?;
            match typ {
                0x10 => {
                    ensure!(data.len() >= 48, "short SI attribute");
                    let t = [
                        u64le(data, 0)?,
                        u64le(data, 8)?,
                        u64le(data, 16)?,
                        u64le(data, 24)?,
                    ];
                    time_sets.push(("SI",at,t,json!({"attribute_id":id,"file_attributes":format!("0x{:08x}",u32le(data,32)?)})));
                }
                0x30 => {
                    ensure!(data.len() >= 66, "short FN attribute");
                    let len = data[64] as usize;
                    let fname = utf16(bytes(data, 66, len * 2)?)?;
                    ensure!(data[65] <= 3, "invalid FN namespace");
                    let v = json!({"attribute_id":id,"filename":fname,"namespace":data[65],"parent_reference":reference(u64le(data,0)?),"allocated_size":u64le(data,40)?,"logical_size":u64le(data,48)?,"file_attributes":format!("0x{:08x}",u32le(data,56)?)});
                    filenames.push(v.clone());
                    let t = [
                        u64le(data, 8)?,
                        u64le(data, 16)?,
                        u64le(data, 24)?,
                        u64le(data, 32)?,
                    ];
                    time_sets.push(("FN", at, t, v));
                }
                0x80 => stream_meta
                    .push(json!({"name":name,"resident":true,"size":size,"attribute_id":id})),
                _ => {}
            }
        } else if typ == 0x80 {
            ensure!(length >= 64, "short nonresident data header");
            stream_meta.push(json!({"name":name,"resident":false,"allocated_size":u64le(attr,40)?,"logical_size":u64le(attr,48)?,"attribute_id":id}));
        } else if matches!(typ, 0x10 | 0x30) {
            bail!("unexpected nonresident SI/FN attribute")
        }
        at += length;
    }
    ensure!(terminated, "missing MFT end-of-attributes marker");
    let mut events = Vec::new();
    for (kind, attr_at, times, details) in time_sets {
        for (i, label) in ["created", "modified", "mft_modified", "accessed"]
            .iter()
            .enumerate()
        {
            events.push(Event::new(source,&format!("mft_{kind}_{label}"),format!("record={index};byte_offset={offset};attribute_offset={attr_at}"),filetime(times[i]),times[i].to_string(),json!({"record":common,"attribute":details,"file_names":filenames,"data_streams":stream_meta,"attribute_list_unresolved":attribute_list})));
        }
    }
    if events.is_empty() {
        events.push(Event::new(source,"mft_record_no_timestamp",format!("record={index};byte_offset={offset}"),None,"",json!({"record":common,"file_names":filenames,"data_streams":stream_meta,"attribute_list_unresolved":attribute_list})));
    }
    Ok((events, attribute_list))
}
pub(super) fn mft(
    path: &Path,
    source: &Source,
    max: u64,
    report: &mut Report,
    sink: &mut dyn FnMut(Event) -> Result<bool>,
) -> Result<()> {
    let size = fs::metadata(path)?.len();
    let mut file = BufReader::new(File::open(path)?);
    let record_size = if let Some(n) = source.record_size {
        n
    } else {
        let mut header = [0u8; 32];
        file.read_exact(&mut header)?;
        ensure!(
            &header[..4] == b"FILE",
            "first MFT record invalid; provide record_size explicitly for extracted stream"
        );
        u32le(&header, 28)? as usize
    };
    ensure!(
        (512..=65536).contains(&record_size) && record_size.is_power_of_two(),
        "record size must be a power of two between 512 and 65536"
    );
    let mut offset = source.start_offset.unwrap_or(0);
    ensure!(
        offset <= size && offset.is_multiple_of(record_size as u64),
        "start_offset must align to record size"
    );
    if offset > 0 {
        report.warn(format!("explicitly skipped first {offset} bytes"))
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut data = vec![0; record_size];
    while offset < size {
        if size - offset < record_size as u64 {
            report.error(format!("partial MFT record at {offset}"));
            return Ok(());
        }
        if !report.take_record(max) {
            return Ok(());
        }
        file.read_exact(&mut data)?;
        let index = offset / record_size as u64;
        if data.iter().all(|&b| b == 0) {
            report.zero_padding_bytes += record_size as u64;
        } else {
            match decode_mft(source, &mut data, offset, index) {
                Ok((events, attr_list)) => {
                    if attr_list {
                        report.warn(format!(
                            "MFT record {index}: attribute-list extensions not resolved"
                        ));
                    }
                    for e in events {
                        if !report.emit(e, sink)? {
                            return Ok(());
                        }
                    }
                }
                Err(e) => report.error(format!("MFT record {index} at {offset}: {e:#}")),
            }
        }
        offset += record_size as u64;
    }
    report.eof = true;
    Ok(())
}
