use proptest::prelude::*;

use super::*;
use crate::appinfo::AppInfo;
use crate::appinfo::writer::{
    Node, Record, app, shard, shard_from_parts, shard_name, shard_of, shards, with_cloud,
    with_parent,
};
use crate::limits::MAX_APPINFO_DEPTH;

fn sample() -> Vec<Record> {
    vec![
        with_cloud(app(10, "Game Ten", "Game"), 1_000_000),
        app(20, "A Tool", "Tool"),
        with_parent(app(30, "Some DLC", "DLC"), Node::Str("10".into())),
    ]
}

/// All sample apps in one shard (shard 3; the writer does not care which
/// shard an app belongs to).
fn sample_shard() -> Vec<u8> {
    let records = sample();
    shard(3, &records.iter().collect::<Vec<_>>())
}

/// The CRC-32 of the header fields, recomputed after a test changed one.
fn fix_header_crc(data: &mut [u8]) {
    let crc = crc32(&data[..40]);
    data[40..44].copy_from_slice(&crc.to_le_bytes());
}

/// Sets header field `field` (0 = magic ... 9 = index CRC) and keeps the
/// header's own checksum right, so the change itself is what is tested.
fn set_header_field(data: &mut [u8], field: usize, value: u32) {
    data[field * 4..field * 4 + 4].copy_from_slice(&value.to_le_bytes());
    fix_header_crc(data);
}

/// An index entry by hand: id, offset, size, then a summary laid out as
/// the README describes it, with `future` extra bytes at its end that a
/// later Steam might add.
fn index_entry(appid: u32, offset: u32, size: u32, future: &[u8]) -> Vec<u8> {
    let mut summary = Vec::new();
    summary.extend(9u32.to_le_bytes()); // change number
    summary.extend(1_700_000_000u32.to_le_bytes()); // last update
    summary.extend([0x77; 8]); // token
    summary.push(1); // prerelease
    summary.extend([0xAB; 20]); // sha1 of the text form
    summary.extend(32u32.to_le_bytes()); // type flag: DLC (the VDF says otherwise)
    summary.extend(99u32.to_le_bytes()); // parent (the VDF says otherwise)
    summary.push(0); // exfgls
    summary.extend(2u32.to_le_bytes()); // two DLC ids
    summary.extend(11u32.to_le_bytes());
    summary.extend(12u32.to_le_bytes());
    summary.extend((-1i32).to_le_bytes()); // release state
    summary.extend(0i32.to_le_bytes());
    summary.extend(0i32.to_le_bytes());
    summary.push(0);
    summary.extend(b"DE US\0"); // override countries
    summary.extend(future);

    let mut out = Vec::new();
    out.extend(appid.to_le_bytes());
    out.extend(offset.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend((summary.len() as u32).to_le_bytes());
    out.extend(summary);
    out
}

#[test]
fn hand_written_v42_bytes() {
    // Written byte by byte from the README, not by the test writer. Two
    // apps; the second one's data comes first, so offsets must be used.
    let table = b"appinfo\0common\0name\0type\0ufs\0quota\0".to_vec();
    let k = |i: u32| i.to_le_bytes();

    let mut kv_a: Vec<u8> = Vec::new(); // app 10
    kv_a.push(0x00);
    kv_a.extend(k(0)); // appinfo
    kv_a.push(0x00);
    kv_a.extend(k(1)); // common
    kv_a.push(0x01);
    kv_a.extend(k(2)); // name
    kv_a.extend(b"Ten\0");
    kv_a.push(0x01);
    kv_a.extend(k(3)); // type
    kv_a.extend(b"Game\0");
    kv_a.push(0x08);
    kv_a.push(0x00);
    kv_a.extend(k(4)); // ufs
    kv_a.push(0x02);
    kv_a.extend(k(5)); // quota
    kv_a.extend(5i32.to_le_bytes());
    kv_a.extend(b"\x08\x08\x08");

    let mut kv_b: Vec<u8> = Vec::new(); // app 20
    kv_b.push(0x00);
    kv_b.extend(k(0));
    kv_b.push(0x00);
    kv_b.extend(k(1));
    kv_b.push(0x01);
    kv_b.extend(k(3)); // type
    kv_b.extend(b"Tool\0");
    kv_b.extend(b"\x08\x08\x08");

    let mut data = Vec::new();
    data.extend([0xB2; 20]); // sha1 of app 20's KeyValues
    data.extend(&kv_b);
    let a_at = data.len() as u32;
    data.extend([0xA1; 20]); // sha1 of app 10's KeyValues
    data.extend(&kv_a);

    let mut index = index_entry(10, a_at, 20 + kv_a.len() as u32, b"\x01\x02\x03");
    index.extend(index_entry(20, 0, 20 + kv_b.len() as u32, b""));

    let mut checked = index.clone();
    checked.extend(&table);
    let fields: [u32; 10] = [
        0x0756_442A,
        1,   // universe
        7,   // shard index
        256, // shard count
        2,   // apps
        index.len() as u32,
        6, // strings
        table.len() as u32,
        data.len() as u32,
        crc32(&checked),
    ];
    let mut bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
    bytes.extend(crc32(&bytes).to_le_bytes());
    bytes.extend(checked);
    bytes.extend(data);

    let parsed = parse_shard(&bytes, 7).unwrap();
    assert_eq!(parsed.count, 256);
    assert_eq!(parsed.file.bad_records, 0);
    assert!(!parsed.file.truncated);
    assert_eq!(
        parsed.file.apps[&10],
        AppInfo {
            name: Some("Ten".into()),
            kind: Some("Game".into()),
            parent: None,
            cloud: Some(true),
            ..AppInfo::default()
        },
        "kind and parent come from the KeyValues, not the summary"
    );
    assert_eq!(parsed.file.apps[&20].kind.as_deref(), Some("Tool"));
}

#[test]
fn the_writer_round_trips() {
    let parsed = parse_shard(&sample_shard(), 3).unwrap();
    assert_eq!(parsed.file.apps.len(), 3);
    assert_eq!(parsed.file.bad_records, 0);
    assert!(!parsed.file.truncated);
    let ten = &parsed.file.apps[&10];
    assert_eq!(ten.name.as_deref(), Some("Game Ten"));
    assert_eq!(ten.cloud, Some(true));
    assert_eq!(parsed.file.apps[&30].parent, Some(10));
}

#[test]
fn an_empty_shard_is_fine() {
    let parsed = parse_shard(&shard(0, &[]), 0).unwrap();
    assert!(parsed.file.apps.is_empty());
    assert!(!parsed.file.truncated);
}

#[test]
fn shard_index_follows_the_readme() {
    // Spot values of the MurmurHash3 finalizer, worked out apart from
    // this code (a few lines of Python) from the README's steps.
    for (appid, index) in [
        (0, 0),
        (1, 183),
        (10, 144),
        (20, 33),
        (730, 46),
        (u32::MAX, 57),
    ] {
        assert_eq!(shard_of(appid), index, "app {appid}");
    }
    assert_eq!(shard_name(10), "appinfo_0a.vdf");
    let all = shards(&sample());
    assert_eq!(all.len(), 256);
    for (index, (name, bytes)) in all.iter().enumerate() {
        let parsed = parse_shard(bytes, index as u32).unwrap();
        assert_eq!(name, &shard_name(index as u32));
        for appid in parsed.file.apps.keys() {
            assert_eq!(shard_of(*appid), index as u32);
        }
    }
}

#[test]
fn a_wrong_header_checksum_refuses_the_shard() {
    let mut data = sample_shard();
    data[40] ^= 0x01;
    assert_eq!(parse_shard(&data, 3).err(), Some(ShardError::BadChecksum));
    // A header field changed without fixing the checksum.
    let mut data = sample_shard();
    data[8] ^= 0x01;
    assert_eq!(parse_shard(&data, 3).err(), Some(ShardError::BadChecksum));
}

#[test]
fn a_wrong_index_checksum_refuses_the_shard() {
    // A byte of the index, and a byte of the string table.
    let index_size = u32::from_le_bytes(sample_shard()[20..24].try_into().unwrap()) as usize;
    for at in [HEADER_BYTES + 2, HEADER_BYTES + index_size + 1] {
        let mut data = sample_shard();
        data[at] ^= 0x40;
        assert_eq!(
            parse_shard(&data, 3).err(),
            Some(ShardError::BadChecksum),
            "byte {at}"
        );
    }
    // The checksum itself wrong.
    let mut data = sample_shard();
    set_header_field(&mut data, 9, 0xDEAD_BEEF);
    assert_eq!(parse_shard(&data, 3).err(), Some(ShardError::BadChecksum));
}

#[test]
fn a_cut_off_shard_is_refused_whole() {
    let data = sample_shard();
    for end in 0..data.len() {
        let result = parse_shard(&data[..end], 3);
        assert!(
            matches!(
                result,
                Err(ShardError::Malformed | ShardError::UnknownVersion)
            ),
            "cut at {end}: {result:?}"
        );
    }
}

#[test]
fn bytes_after_the_data_are_ignored() {
    let mut data = sample_shard();
    data.extend(b"trailing");
    assert_eq!(parse_shard(&data, 3).unwrap().file.apps.len(), 3);
}

#[test]
fn other_versions_are_unknown() {
    for magic in [0x0756_442B, 0x0756_4429, 0x0756_4428, 0x1234_5678] {
        let mut data = sample_shard();
        set_header_field(&mut data, 0, magic);
        assert_eq!(
            parse_shard(&data, 3).err(),
            Some(ShardError::UnknownVersion),
            "{magic:#x}"
        );
    }
}

#[test]
fn the_shard_index_must_match_the_name_and_the_count() {
    assert_eq!(
        parse_shard(&sample_shard(), 4).err(),
        Some(ShardError::Malformed)
    );
    // Index at or above the count.
    let mut data = sample_shard();
    set_header_field(&mut data, 3, 3);
    assert_eq!(parse_shard(&data, 3).err(), Some(ShardError::Malformed));
    // More shards than two hex digits can name.
    let mut data = sample_shard();
    set_header_field(&mut data, 3, 257);
    assert_eq!(parse_shard(&data, 3).err(), Some(ShardError::Malformed));
    // A smaller count is fine.
    let mut data = sample_shard();
    set_header_field(&mut data, 3, 16);
    assert_eq!(parse_shard(&data, 3).unwrap().count, 16);
}

#[test]
fn sizes_past_the_end_are_refused() {
    for field in [5, 7, 8] {
        let mut data = sample_shard();
        set_header_field(&mut data, field, u32::MAX);
        assert_eq!(
            parse_shard(&data, 3).err(),
            Some(ShardError::Malformed),
            "field {field}"
        );
    }
}

#[test]
fn a_string_count_above_the_table_is_refused() {
    let mut data = sample_shard();
    set_header_field(&mut data, 6, u32::MAX);
    assert_eq!(parse_shard(&data, 3).err(), Some(ShardError::Malformed));
}

/// A shard with one app per KeyValues blob, every index entry pointing at
/// its own data, and this string table.
fn shard_of_blobs(blobs: &[(u32, Vec<u8>)], table: &[u8], strings: u32) -> Vec<u8> {
    let mut index = Vec::new();
    let mut data = Vec::new();
    for (appid, kv) in blobs {
        index.extend(index_entry(
            *appid,
            data.len() as u32,
            (20 + kv.len()) as u32,
            b"",
        ));
        data.extend([0u8; 20]);
        data.extend(kv);
    }
    shard_from_parts(0, blobs.len() as u32, &index, strings, table, &data)
}

/// `{appinfo {common {name "<name>"}}}` with keys 0, 1, 2.
fn named(name: &str) -> Vec<u8> {
    let mut kv = vec![0x00];
    kv.extend(0u32.to_le_bytes());
    kv.push(0x00);
    kv.extend(1u32.to_le_bytes());
    kv.push(0x01);
    kv.extend(2u32.to_le_bytes());
    kv.extend(name.as_bytes());
    kv.extend(b"\0\x08\x08\x08");
    kv
}

const TABLE: &[u8] = b"appinfo\0common\0name\0";

#[test]
fn a_key_index_outside_the_table_breaks_only_its_record() {
    let mut bad = vec![0x00];
    bad.extend(3u32.to_le_bytes()); // the table has 3 strings: 0, 1, 2
    bad.push(0x08);
    let data = shard_of_blobs(&[(5, bad), (6, named("Six"))], TABLE, 3);
    let parsed = parse_shard(&data, 0).unwrap();
    assert_eq!(parsed.file.bad_records, 1);
    assert_eq!(parsed.file.apps[&6].name.as_deref(), Some("Six"));
}

#[test]
fn a_data_entry_outside_the_data_breaks_only_its_record() {
    let mut index = index_entry(5, 1_000, 30, b""); // past the end
    index.extend(index_entry(6, 0, 10, b"")); // shorter than its sha1
    let kv = named("Seven");
    index.extend(index_entry(7, 0, (20 + kv.len()) as u32, b""));
    let mut data = vec![0u8; 20];
    data.extend(&kv);
    let shard = shard_from_parts(0, 3, &index, 3, TABLE, &data);
    let parsed = parse_shard(&shard, 0).unwrap();
    assert_eq!(parsed.file.bad_records, 2);
    assert_eq!(parsed.file.apps.keys().copied().collect::<Vec<_>>(), [7]);
}

#[test]
fn an_index_shorter_than_its_count_keeps_what_is_there() {
    let kv = named("Five");
    let index = index_entry(5, 0, (20 + kv.len()) as u32, b"");
    let mut data = vec![0u8; 20];
    data.extend(&kv);
    // The header promises 4 apps; the index holds one.
    let shard = shard_from_parts(0, 4, &index, 3, TABLE, &data);
    let parsed = parse_shard(&shard, 0).unwrap();
    assert!(parsed.file.truncated);
    assert_eq!(parsed.file.apps[&5].name.as_deref(), Some("Five"));
    // A summary size past the end of the index.
    let mut index = index.clone();
    index.extend(5u32.to_le_bytes());
    index.extend(0u32.to_le_bytes());
    index.extend(0u32.to_le_bytes());
    index.extend(u32::MAX.to_le_bytes());
    let shard = shard_from_parts(0, 2, &index, 3, TABLE, &data);
    let parsed = parse_shard(&shard, 0).unwrap();
    assert!(parsed.file.truncated);
    assert_eq!(parsed.file.apps.len(), 1);
}

#[test]
fn an_index_longer_than_its_count_is_damaged() {
    let kv = named("Five");
    let mut index = index_entry(5, 0, (20 + kv.len()) as u32, b"");
    index.extend(index_entry(6, 0, (20 + kv.len()) as u32, b""));
    let mut data = vec![0u8; 20];
    data.extend(&kv);
    let shard = shard_from_parts(0, 1, &index, 3, TABLE, &data);
    let parsed = parse_shard(&shard, 0).unwrap();
    assert!(parsed.file.truncated);
    assert_eq!(parsed.file.apps.keys().copied().collect::<Vec<_>>(), [5]);
}

/// Red team: an index of many entries naming the same big data entry made
/// the read parse it once per entry (a shard of 64 MiB could take hours).
#[test]
fn entries_sharing_their_data_stop_the_index() {
    let kv = named(&"x".repeat(10_000));
    let size = (20 + kv.len()) as u32;
    let mut index = Vec::new();
    for appid in 1..=1_000u32 {
        index.extend(index_entry(appid, 0, size, b""));
    }
    let mut data = vec![0u8; 20];
    data.extend(&kv);
    let shard = shard_from_parts(0, 1_000, &index, 3, TABLE, &data);
    let parsed = parse_shard(&shard, 0).unwrap();
    assert!(parsed.file.truncated);
    assert_eq!(parsed.file.apps.keys().copied().collect::<Vec<_>>(), [1]);
}

#[test]
fn the_first_record_of_an_app_wins() {
    let data = shard_of_blobs(&[(5, named("First")), (5, named("Second"))], TABLE, 3);
    let parsed = parse_shard(&data, 0).unwrap();
    assert_eq!(parsed.file.apps[&5].name.as_deref(), Some("First"));
}

#[test]
fn deep_nesting_in_a_record_is_refused() {
    let mut deep = Node::Str("x".into());
    for _ in 0..(MAX_APPINFO_DEPTH + 5) {
        deep = Node::Obj(vec![("k".into(), deep)]);
    }
    let records = [
        Record {
            appid: 5,
            tree: deep,
        },
        app(6, "Six", "Game"),
    ];
    let parsed = parse_shard(&shard(0, &records.iter().collect::<Vec<_>>()), 0).unwrap();
    assert_eq!(parsed.file.bad_records, 1);
    assert_eq!(parsed.file.apps.keys().copied().collect::<Vec<_>>(), [6]);
}

#[test]
fn nesting_at_the_limit_is_fine() {
    // appinfo (1) > common (2) > ... objects down to the limit.
    let mut deep = Node::Str("x".into());
    for _ in 0..(MAX_APPINFO_DEPTH - 1) {
        deep = Node::Obj(vec![("k".into(), deep)]);
    }
    let record = Record {
        appid: 5,
        tree: Node::Obj(vec![(
            "appinfo".into(),
            Node::Obj(vec![
                (
                    "common".into(),
                    Node::Obj(vec![("name".into(), Node::Str("Five".into()))]),
                ),
                ("deep".into(), deep),
            ]),
        )]),
    };
    let parsed = parse_shard(&shard(0, &[&record]), 0).unwrap();
    assert_eq!(parsed.file.bad_records, 0);
    assert_eq!(parsed.file.apps[&5].name.as_deref(), Some("Five"));
}

#[test]
fn garbage_never_panics() {
    let data = sample_shard();
    for end in 0..data.len() {
        let _ = parse_shard(&data[..end], 3);
    }
    for i in 0..data.len() {
        let mut bad = data.clone();
        bad[i] ^= 0xFF;
        let _ = parse_shard(&bad, 3);
        // The same with the header checksum fixed, so the change reaches
        // past the header check.
        if i < 40 {
            fix_header_crc(&mut bad);
            let _ = parse_shard(&bad, 3);
        }
    }
}

/// An index of random entries over random data, with good checksums, so
/// the generated input reaches the index and the KeyValues.
fn random_index_entry() -> impl Strategy<Value = Vec<u8>> {
    (
        any::<u32>(),
        0u32..256,
        0u32..256,
        prop_oneof![Just(0u32), 0u32..64, Just(u32::MAX)],
    )
        .prop_map(|(appid, offset, size, summary)| {
            let mut out = Vec::new();
            for field in [appid, offset, size, summary] {
                out.extend(field.to_le_bytes());
            }
            out.extend(vec![0u8; (summary as usize).min(64)]);
            out
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn random_index_and_data_never_panic(
        entries in proptest::collection::vec(random_index_entry(), 0..6),
        app_count in 0u32..8,
        data in proptest::collection::vec(any::<u8>(), 0..256),
        strings in 0u32..6,
    ) {
        let index = entries.concat();
        let shard = shard_from_parts(0, app_count, &index, strings, TABLE, &data);
        if let Ok(parsed) = parse_shard(&shard, 0) {
            prop_assert!(parsed.file.apps.len() <= app_count as usize);
        }
    }

    #[test]
    fn a_valid_shard_with_one_byte_changed_never_panics(
        at in any::<proptest::sample::Index>(),
        byte in any::<u8>(),
    ) {
        let mut data = sample_shard();
        let i = at.index(data.len());
        data[i] = byte;
        let _ = parse_shard(&data, 3);
    }
}
