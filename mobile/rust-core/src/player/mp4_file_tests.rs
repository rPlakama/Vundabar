use super::*;

fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_be_bytes()).collect()
}

fn stts_table(entries: &[(u32, u32)]) -> Vec<u8> {
    let mut out = u32s(&[0, entries.len() as u32]);
    for &(count, delta) in entries {
        out.extend_from_slice(&u32s(&[count, delta]));
    }
    out
}

fn ctts_table(version_flags: u32, entries: &[(u32, i64)]) -> Vec<u8> {
    let mut out = u32s(&[version_flags, entries.len() as u32]);
    for &(count, offset) in entries {
        out.extend_from_slice(&u32s(&[count, offset as i32 as u32]));
    }
    out
}

fn stsc_table(entries: &[(u32, u32, u32)]) -> Vec<u8> {
    let mut out = u32s(&[0, entries.len() as u32]);
    for &(first, count, desc) in entries {
        out.extend_from_slice(&u32s(&[first, count, desc]));
    }
    out
}

fn u32_list_table(values: &[u32]) -> Vec<u8> {
    let mut out = u32s(&[0, values.len() as u32]);
    out.extend_from_slice(&u32s(values));
    out
}

#[test]
fn assembles_chunked_samples_with_ctts_and_sync_map() {
    // stsz: sizes 10,20,30,40,50
    let mut stsz = u32s(&[0, 0, 5]);
    stsz.extend_from_slice(&u32s(&[10, 20, 30, 40, 50]));
    // stts: 2 samples @1000 ticks, 3 samples @2000 ticks (timescale 1000).
    let stts = stts_table(&[(2, 1000), (3, 2000)]);
    // ctts version 0, all 5 samples with +50 ticks.
    let ctts = ctts_table(0, &[(5, 50)]);
    // stsc: chunk 1 has 2 samples, chunk 2+ has 3 samples.
    let stsc = stsc_table(&[(1, 2, 1), (2, 3, 1)]);
    // stco: chunk offsets 1000 and 5000.
    let stco = u32_list_table(&[1000, 5000]);
    // stss: samples 1, 3, 5 are sync.
    let stss = u32_list_table(&[1, 3, 5]);
    let total_len = 10_000u64;

    // Drive the public-ish pieces directly: parse + assemble.
    let (count, default_size, sizes) = parse_stsz(&stsz).unwrap_or_else(|err| panic!("{err}"));
    let chunks = parse_stco(&stco).unwrap_or_else(|err| panic!("{err}"));
    let sync = parse_stss(&stss, count).unwrap_or_else(|err| panic!("{err}"));
    let stts_entries = parse_stts(&stts).unwrap_or_else(|err| panic!("{err}"));
    let ctts_map = expand_ctts(
        parse_ctts(&ctts).unwrap_or_else(|err| panic!("{err}")),
        count as usize,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let stsc_entries = parse_stsc(&stsc).unwrap_or_else(|err| panic!("{err}"));
    let samples = assemble_samples(
        count,
        default_size,
        &sizes,
        &stts_entries,
        Some(&ctts_map),
        &stsc_entries,
        &chunks,
        Some(&sync),
        1_000,
        total_len,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(samples.len(), 5);
    let offsets: Vec<u64> = samples.iter().map(|s| s.offset).collect();
    assert_eq!(offsets, vec![1000, 1010, 5000, 5030, 5070]);
    let sizes_out: Vec<u32> = samples.iter().map(|s| s.size).collect();
    assert_eq!(sizes_out, vec![10, 20, 30, 40, 50]);
    let pts: Vec<i64> = samples.iter().map(|s| s.pts_us).collect();
    assert_eq!(pts, vec![50_000, 1_050_000, 2_050_000, 4_050_000, 6_050_000]);
    let durations: Vec<i64> = samples.iter().map(|s| s.duration_us).collect();
    assert_eq!(durations, vec![1_000_000, 1_000_000, 2_000_000, 2_000_000, 2_000_000]);
    let keys: Vec<bool> = samples.iter().map(|s| s.keyframe).collect();
    assert_eq!(keys, vec![true, false, true, false, true]);
}

#[test]
fn negative_ctts_version1_and_default_sample_size() {
    let stsz = u32s(&[0, 20, 3]); // default size 20, no size table
    let stts = stts_table(&[(3, 100)]);
    // ctts version 1 (signed): 1 sample +10, 2 samples -20.
    let ctts = ctts_table(0x0100_0000, &[(1, 10), (2, -20)]);
    let stsc = stsc_table(&[(1, 3, 1)]);
    let stco = u32_list_table(&[100]);
    let (count, default_size, sizes) =
        parse_stsz(&stsz).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(count, 3);
    assert_eq!(default_size, 20);
    assert!(sizes.is_empty());
    let ctts_map = expand_ctts(
        parse_ctts(&ctts).unwrap_or_else(|err| panic!("{err}")),
        count as usize,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(ctts_map, vec![10, -20, -20]);
    let samples = assemble_samples(
        count,
        default_size,
        &sizes,
        &parse_stts(&stts).unwrap_or_else(|err| panic!("{err}")),
        Some(&ctts_map),
        &parse_stsc(&stsc).unwrap_or_else(|err| panic!("{err}")),
        &parse_stco(&stco).unwrap_or_else(|err| panic!("{err}")),
        None,
        1_000,
        10_000,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0].offset, 100);
    assert_eq!(samples[1].offset, 120);
    assert_eq!(samples[2].offset, 140);
    assert_eq!(samples[0].pts_us, 10_000);
    assert_eq!(samples[1].pts_us, 80_000);
    assert_eq!(samples[2].pts_us, 180_000);
    assert!(samples.iter().all(|sample| sample.keyframe));
}

#[test]
fn rejects_truncated_and_inconsistent_tables() {
    let short_stts = u32s(&[0, 1, 2]);
    assert!(parse_stts(&short_stts).is_err());
    let empty_stts = u32s(&[0, 0]);
    assert!(parse_stts(&empty_stts).is_err());
    let bad_stsz = u32s(&[0, 0, 4, 10]);
    assert!(parse_stsz(&bad_stsz).is_err());
    let bad_stco = u32s(&[0, 2, 100]);
    assert!(parse_stco(&bad_stco).is_err());
    let bad_stss = u32s(&[0, 1, 9]);
    let map = parse_stss(&bad_stss, 4).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(map, vec![false, false, false, false]);

    // Sample extends past EOF.
    let stts = parse_stts(&stts_table(&[(1, 1)])).unwrap_or_else(|err| panic!("{err}"));
    let stsc = parse_stsc(&stsc_table(&[(1, 1, 1)])).unwrap_or_else(|err| panic!("{err}"));
    let chunks = vec![999];
    let sizes = vec![10u32];
    let err = assemble_samples(1, 0, &sizes, &stts, None, &stsc, &chunks, None, 1000, 1000);
    assert!(err.is_err());

    // Chunk table shorter than samples.
    let stts2 = parse_stts(&stts_table(&[(5, 1)])).unwrap_or_else(|err| panic!("{err}"));
    let stsc2 = parse_stsc(&stsc_table(&[(1, 1, 1)])).unwrap_or_else(|err| panic!("{err}"));
    let sizes2 = vec![1u32; 5];
    let err = assemble_samples(5, 0, &sizes2, &stts2, None, &stsc2, &[0], None, 1000, 1000);
    assert!(err.is_err());
}
