use proptest::prelude::*;

use super::writer::{Node, Record, app, file, with_cloud, with_parent, with_ufs};
use super::*;

fn sample() -> Vec<Record> {
    vec![
        with_cloud(app(10, "Game Ten", "Game"), 1_000_000),
        app(20, "A Tool", "Tool"),
        with_parent(app(30, "Some DLC", "DLC"), Node::Str("10".into())),
    ]
}

/// The 60 bytes between a record's size and its KeyValues, written out
/// field by field from the format, never from the parser's own constant.
/// The bytes are not zero, so a parser that skips too few or too many
/// lands on garbage and the hand-written tests fail.
fn record_header() -> Vec<u8> {
    let mut header = Vec::new();
    header.extend([0x02, 0x00, 0x00, 0x00]); // state u32
    header.extend([0x10, 0x20, 0x30, 0x40]); // last update u32
    header.extend([0x11; 8]); // token u64
    header.extend([0xAA; 20]); // sha1 of the text form
    header.extend([0x05, 0x00, 0x00, 0x00]); // change number u32
    header.extend([0xBB; 20]); // sha1 of the binary data
    header
}

/// A record: app id, size, the 60-byte header, then KeyValues.
fn record(appid: u32, kv: &[u8]) -> Vec<u8> {
    let header = record_header();
    let mut out = appid.to_le_bytes().to_vec();
    out.extend(((header.len() + kv.len()) as u32).to_le_bytes());
    out.extend(header);
    out.extend(kv);
    out
}

#[test]
fn the_record_header_is_sixty_bytes() {
    assert_eq!(record_header().len(), 4 + 4 + 8 + 20 + 4 + 20);
    assert_eq!(record_header().len(), 60);
}

#[test]
fn hand_written_v40_bytes() {
    // Written byte by byte from the format, not by the test writer.
    let mut kv: Vec<u8> = Vec::new();
    kv.extend(b"\x00appinfo\x00");
    kv.extend(b"\x02appid\x00\x0a\x00\x00\x00"); // int32 10
    kv.extend(b"\x00common\x00");
    kv.extend(b"\x01name\x00Ten\x00");
    kv.extend(b"\x01TYPE\x00game\x00"); // key in other letter case
    kv.extend(b"\x07parent\x00\x05\x00\x00\x00\x00\x00\x00\x00"); // uint64 5
    kv.extend(b"\x05wide\x00a\x00b\x00\x00\x00"); // wide string, skipped
    kv.extend(b"\x08");
    kv.extend(b"\x00ufs\x00");
    kv.extend(b"\x02quota\x00\x00\x00\x00\x00"); // quota 0
    kv.extend(b"\x02maxnumfiles\x00\x03\x00\x00\x00"); // 3 files
    kv.extend(b"\x08\x08\x08");
    let mut data = b"\x28\x44\x56\x07\x01\x00\x00\x00".to_vec();
    data.extend(record(10, &kv));
    data.extend(b"\x00\x00\x00\x00");

    let parsed = parse(&data).unwrap();
    assert_eq!(parsed.bad_records, 0);
    assert_eq!(
        parsed.apps[&10],
        AppInfo {
            name: Some("Ten".into()),
            kind: Some("game".into()),
            parent: Some(5),
            cloud: Some(true),
        },
        "a file count alone means Steam Cloud"
    );
}

#[test]
fn hand_written_v41_bytes() {
    let k = |i: u32| i.to_le_bytes();
    let mut kv: Vec<u8> = Vec::new();
    kv.push(0x00);
    kv.extend(k(0)); // appinfo
    kv.push(0x00);
    kv.extend(k(1)); // common
    kv.push(0x01);
    kv.extend(k(2)); // name
    kv.extend(b"Twenty\x00");
    kv.push(0x01);
    kv.extend(k(3)); // type
    kv.extend(b"DLC\x00");
    kv.push(0x08);
    kv.push(0x00);
    kv.extend(k(4)); // ufs
    kv.push(0x02);
    kv.extend(k(5)); // quota
    kv.extend(1i32.to_le_bytes()); // the smallest quota that counts
    kv.extend(b"\x08\x08\x08");
    let mut body = record(20, &kv);
    body.extend(b"\x00\x00\x00\x00");
    let mut data = b"\x29\x44\x56\x07\x01\x00\x00\x00".to_vec();
    data.extend(((16 + body.len()) as u64).to_le_bytes());
    data.extend(body);
    data.extend(6u32.to_le_bytes());
    data.extend(b"appinfo\x00common\x00name\x00type\x00ufs\x00quota\x00");

    let parsed = parse(&data).unwrap();
    assert_eq!(
        parsed.apps[&20],
        AppInfo {
            name: Some("Twenty".into()),
            kind: Some("DLC".into()),
            parent: None,
            cloud: Some(true),
        }
    );
}

#[test]
fn cloud_needs_a_quota_or_a_file_count_above_zero() {
    let cases = [
        (Node::I32(0), Node::I32(0), Some(false)),
        (Node::I32(1), Node::I32(0), Some(true)),
        (Node::I32(-5), Node::I32(0), Some(false)),
        (Node::I32(0), Node::I32(1), Some(true)),
        (Node::U64(1), Node::I32(0), Some(true)),
        (Node::I64(0), Node::U64(0), Some(false)),
        (Node::Str("100".into()), Node::Str("0".into()), Some(true)),
        (Node::Str("+1".into()), Node::Float, Some(false)),
    ];
    for (i, (quota, max_files, cloud)) in cases.into_iter().enumerate() {
        let data = file(41, &[with_ufs(app(7, "G", "Game"), quota, max_files)]);
        assert_eq!(parse(&data).unwrap().apps[&7].cloud, cloud, "case {i}");
    }
    let no_ufs = file(40, &[app(7, "G", "Game")]);
    assert_eq!(parse(&no_ufs).unwrap().apps[&7].cloud, None);
}

#[test]
fn parent_in_every_number_form() {
    for (node, parent) in [
        (Node::I32(10), Some(10)),
        (Node::U64(10), Some(10)),
        (Node::I64(10), Some(10)),
        (Node::Str("10".into()), Some(10)),
        (Node::I32(-1), None),
        (Node::I32(0), None),
        (Node::U64(1 << 40), None),
        (Node::Str("10x".into()), None),
    ] {
        let data = file(40, &[with_parent(app(7, "D", "DLC"), node.clone())]);
        assert_eq!(parse(&data).unwrap().apps[&7].parent, parent, "{node:?}");
    }
}

#[test]
fn reads_both_versions_the_same() {
    for version in [40, 41] {
        let parsed = parse(&file(version, &sample())).unwrap();
        assert_eq!(parsed.apps.len(), 3, "v{version}");
        assert_eq!(parsed.bad_records, 0);
        assert!(!parsed.truncated);
        let ten = &parsed.apps[&10];
        assert_eq!(ten.name.as_deref(), Some("Game Ten"));
        assert_eq!(ten.kind.as_deref(), Some("Game"));
        assert_eq!(ten.cloud, Some(true));
        assert_eq!(parsed.apps[&20].cloud, None);
        assert_eq!(parsed.apps[&30].parent, Some(10));
    }
}

#[test]
fn only_the_first_object_of_a_record_counts() {
    let mut record = app(7, "Real", "Game");
    if let Node::Obj(top) = &mut record.tree {
        top.push((
            "decoy".into(),
            Node::Obj(vec![(
                "common".into(),
                Node::Obj(vec![("name".into(), Node::Str("Fake".into()))]),
            )]),
        ));
    }
    let parsed = parse(&file(41, &[record])).unwrap();
    assert_eq!(parsed.apps[&7].name.as_deref(), Some("Real"));
}

#[test]
fn unknown_magic_and_short_files_are_refused() {
    let mut data = file(41, &sample());
    data[0] = 0x30;
    assert_eq!(parse(&data).err(), Some(AppInfoError::UnknownVersion));
    assert_eq!(parse(&[0x29, 0x44]).err(), Some(AppInfoError::Malformed));
    assert_eq!(parse(&[]).err(), Some(AppInfoError::Malformed));
}

#[test]
fn a_bad_string_table_is_refused() {
    let mut data = file(41, &sample());
    data[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(parse(&data).err(), Some(AppInfoError::Malformed));
    let mut data = file(41, &sample());
    data[8..16].copy_from_slice(&3u64.to_le_bytes());
    assert_eq!(parse(&data).err(), Some(AppInfoError::Malformed));
    // A count far above what the table holds.
    let mut data = file(41, &sample());
    let table_at = u64::from_le_bytes(data[8..16].try_into().unwrap()) as usize;
    data[table_at..table_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse(&data).err(), Some(AppInfoError::Malformed));
}

#[test]
fn a_key_index_outside_the_table_breaks_only_its_record() {
    let mut kv = vec![0x00];
    kv.extend(99u32.to_le_bytes());
    kv.push(0x08);
    let mut body = record(5, &kv);
    body.extend(0u32.to_le_bytes());
    let mut data = b"\x29\x44\x56\x07\x01\x00\x00\x00".to_vec();
    data.extend(((16 + body.len()) as u64).to_le_bytes());
    data.extend(body);
    data.extend(1u32.to_le_bytes());
    data.extend(b"appinfo\x00");
    let parsed = parse(&data).unwrap();
    assert_eq!(parsed.bad_records, 1);
}

#[test]
fn a_cut_off_file_keeps_the_records_before_the_cut() {
    let data = file(40, &sample());
    let cut = &data[..data.len() - 20];
    let parsed = parse(cut).unwrap();
    assert!(parsed.truncated);
    assert_eq!(
        parsed.apps.keys().copied().collect::<Vec<_>>(),
        vec![10, 20]
    );
}

#[test]
fn a_broken_record_is_skipped_alone() {
    let mut data = file(40, &sample());
    // The first record's first type byte sits after the file header
    // (8), the record's id and size (8) and its header.
    data[8 + 8 + RECORD_HEADER] = 0x42;
    let parsed = parse(&data).unwrap();
    assert_eq!(parsed.bad_records, 1);
    assert_eq!(
        parsed.apps.keys().copied().collect::<Vec<_>>(),
        vec![20, 30]
    );
}

#[test]
fn deep_nesting_in_a_record_is_refused() {
    let mut deep = Node::Str("x".into());
    for _ in 0..(MAX_APPINFO_DEPTH + 5) {
        deep = Node::Obj(vec![("k".into(), deep)]);
    }
    let records = [Record {
        appid: 5,
        tree: deep,
    }];
    let parsed = parse(&file(41, &records)).unwrap();
    assert_eq!(parsed.bad_records, 1);
}

#[test]
fn many_pairs_on_one_long_key_parse_fine() {
    // The red team's key bomb: thousands of values under one 64 KiB key.
    // Keys are never copied, so this is cheap (memory is checked in
    // `tests/memory.rs`).
    let long_key = "k".repeat(64 * 1024);
    let pairs: Vec<(String, Node)> = (0..4_000)
        .map(|_| (long_key.clone(), Node::Float))
        .collect();
    let records = [Record {
        appid: 5,
        tree: Node::Obj(pairs),
    }];
    let parsed = parse(&file(41, &records)).unwrap();
    assert_eq!(parsed.bad_records, 0);
}

#[test]
fn garbage_never_panics() {
    // Every prefix of a valid file, and every single byte flipped, must
    // give an answer (good or bad), not a panic.
    for version in [40, 41] {
        let data = file(version, &sample());
        for end in 0..data.len() {
            let _ = parse(&data[..end]);
        }
        for i in 0..data.len() {
            let mut bad = data.clone();
            bad[i] ^= 0xFF;
            let _ = parse(&bad);
        }
    }
}

/// A file with a valid header and records of random bytes, so the
/// generated input reaches the record and KeyValues parsing instead of
/// dying at the magic number.
fn file_with_random_records(v41: bool, records: &[(u32, Vec<u8>)], table: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for (appid, bytes) in records {
        body.extend(appid.max(&1).to_le_bytes());
        body.extend((bytes.len() as u32).to_le_bytes());
        body.extend(bytes);
    }
    body.extend(0u32.to_le_bytes());
    let mut out = Vec::new();
    if v41 {
        out.extend(MAGIC_V41.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(((16 + body.len()) as u64).to_le_bytes());
        out.extend(body);
        // A valid table first, so v41 records get read too; random bytes
        // after it are never looked at but make the file messier.
        out.extend(3u32.to_le_bytes());
        out.extend(b"common\x00ufs\x00name\x00");
        out.extend(table);
    } else {
        out.extend(MAGIC_V40.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(body);
    }
    out
}

/// Random KeyValues bytes behind a real record header, built from the
/// type bytes and short keys the parser knows.
fn kv_bytes() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        Just(b"\x00common\x00".to_vec()),
        Just(b"\x00ufs\x00".to_vec()),
        Just(b"\x01name\x00x\x00".to_vec()),
        Just(b"\x02quota\x00\x01\x00\x00\x00".to_vec()),
        Just(b"\x07parent\x00\x01\x00\x00\x00\x00\x00\x00\x00".to_vec()),
        Just(b"\x05w\x00a\x00\x00\x00".to_vec()),
        Just(vec![0x08]),
        proptest::collection::vec(any::<u8>(), 0..8),
    ];
    proptest::collection::vec(piece, 0..24).prop_map(|pieces| {
        let mut out = vec![0u8; RECORD_HEADER];
        out.extend(pieces.concat());
        out
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn records_of_random_bytes_never_panic(
        v41 in any::<bool>(),
        records in proptest::collection::vec((any::<u32>(), kv_bytes()), 0..6),
        table in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let data = file_with_random_records(v41, &records, &table);
        if let Ok(parsed) = parse(&data) {
            prop_assert!(parsed.apps.len() <= records.len());
        }
    }

    #[test]
    fn a_valid_file_with_one_byte_changed_never_panics(
        version in prop_oneof![Just(40u32), Just(41u32)],
        at in any::<proptest::sample::Index>(),
        byte in any::<u8>(),
    ) {
        let mut data = file(version, &sample());
        let i = at.index(data.len());
        data[i] = byte;
        let _ = parse(&data);
    }
}
