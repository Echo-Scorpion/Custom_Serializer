#![cfg(feature = "derive")]

use custom_serializer::{General, Limits, Presence, Record, RowIndex};

#[derive(Record, Debug, PartialEq)]
#[record(id = 32, version = 4)]
struct Part<'a> {
    #[field(id = 1, max_len = 34)]
    code: &'a str,
    #[field(id = 2)]
    qty: i64,
    #[field(id = 3, max_len = 12)]
    label: Presence<&'a str>,
    #[field(id = 4)]
    ready: bool,
}

#[cfg(feature = "bindings")]
#[test]
fn a_dynamic_relay_checks_the_whole_general_frame_before_serving_ranges() {
    use custom_serializer::{Error, Template};

    let template = General::encode::<Part>(&[]).unwrap();
    let codec = Template::from_bytes(&template).unwrap();
    let bytes = General::encode(&fixture()).unwrap();
    let relay = codec.prepare_frame(&bytes, Limits::portable()).unwrap();
    assert_eq!(relay.as_bytes(), bytes);
    let mut out = Vec::new();
    relay.copy_selected_into(&[1, 0, 1], &mut out).unwrap();
    let mut expected = Vec::new();
    General::prepare(&fixture())
        .unwrap()
        .copy_selected_into(&[1, 0, 1], &mut expected)
        .unwrap();
    assert_eq!(out, expected);
    let empty = codec.prepare_frame(&template, Limits::portable()).unwrap();
    assert!(empty.is_empty());
    for end in 0..bytes.len() {
        assert!(codec
            .prepare_frame(&bytes[..end], Limits::portable())
            .is_err());
    }
    for bit in 0..bytes.len() * 8 {
        let mut data = bytes.clone();
        data[bit / 8] ^= 1 << (bit % 8);
        let accepted = General::decode::<Part>(&data).is_ok();
        assert_eq!(
            codec.prepare_frame(&data, Limits::portable()).is_ok(),
            accepted,
            "bit {bit}"
        );
    }
    let mut damaged = bytes.clone();
    *damaged.last_mut().unwrap() = 2;
    assert!(codec.prepare_frame(&damaged, Limits::portable()).is_err());
    for limits in [
        Limits {
            max_rows: 3,
            ..Limits::portable()
        },
        Limits {
            max_cells: 15,
            ..Limits::portable()
        },
        Limits {
            max_frame_bytes: bytes.len() - 1,
            ..Limits::portable()
        },
        Limits {
            max_row_storage: 15,
            ..Limits::portable()
        },
        Limits {
            max_value_bytes: 2,
            ..Limits::portable()
        },
    ] {
        assert!(matches!(
            codec.prepare_frame(&bytes, limits),
            Err(Error::Limit(_))
        ));
    }
    #[cfg(feature = "compact")]
    assert!(codec
        .prepare_frame(
            &custom_serializer::Compact::encode(&fixture()).unwrap(),
            Limits::portable()
        )
        .is_err());
}

#[cfg(feature = "bindings")]
#[test]
fn a_relay_can_borrow_verified_input_and_reuse_its_offset_storage() {
    use custom_serializer::{FrameRows, Template};
    let schema = General::encode::<Part>(&[]).unwrap();
    let codec = Template::from_bytes(&schema).unwrap();
    let limits = Limits::portable();
    let bytes = General::encode(&fixture()).unwrap();
    let mut offsets = Vec::with_capacity(8);
    offsets.push(u32::MAX);
    let storage = offsets.as_ptr();
    let rows = codec
        .index_frame_into(&bytes, &mut offsets, &limits)
        .unwrap();
    let typed = General::index::<Part>(&bytes).unwrap();
    let prepared = General::prepare(&fixture()).unwrap();
    let write = |view: FrameRows<'_>| {
        assert_eq!(view.len(), 4);
        assert!(!view.is_empty());
        let mut out = Vec::new();
        view.select(&[1, 3, 1, 0])
            .unwrap()
            .write_into(&mut out)
            .unwrap();
        assert!(view.select(&[4]).is_err());
        assert!(view.select_range(0..5).is_err());
        out
    };
    assert_eq!(write(rows), write(typed.view()));
    assert_eq!(write(rows), write(prepared.view()));
    let page = rows.select_range(1..4).unwrap();
    for segment in page.segments() {
        if let Some(at) = segment.frame_offset {
            assert_eq!(segment.bytes.as_ptr(), bytes[at..].as_ptr());
        }
    }
    assert_eq!(offsets.as_ptr(), storage);
    assert_eq!(offsets.len(), 4);
    let mut damaged = bytes.clone();
    *damaged.last_mut().unwrap() = 2;
    assert!(codec
        .index_frame_into(&damaged, &mut offsets, &limits)
        .is_err());
    assert!(offsets.is_empty());
    assert!(codec
        .index_frame_into(&schema, &mut offsets, &limits)
        .unwrap()
        .is_empty());
    assert_eq!(offsets.as_ptr(), storage);
}

#[cfg(feature = "bindings")]
#[test]
fn retaining_an_owned_frame_keeps_its_allocation_after_validation() {
    use custom_serializer::Template;
    let schema = General::encode::<Part>(&[]).unwrap();
    let codec = Template::from_bytes(&schema).unwrap();
    let mut bytes = General::encode(&fixture()).unwrap();
    bytes.reserve(4096);
    let cap = bytes.capacity();
    let ptr = bytes.as_ptr();
    let limits = Limits::portable();
    let batch = codec.prepare_owned_frame(bytes, limits).unwrap();
    assert_eq!(batch.as_bytes().as_ptr(), ptr);
    assert!(batch.allocated_bytes() >= cap + 4 * batch.len());
    let mut offset = vec![u32::MAX; 4];
    let mut out = vec![255; 8192];
    let old = out.as_ptr();
    let partial = batch.view().select_range(0..2).unwrap();
    partial.write_into(&mut out).unwrap();
    assert_eq!(out.as_ptr(), old);
    assert_eq!(out, General::encode(&fixture()[..2]).unwrap());
    for bit in 0..batch.as_bytes().len() * 8 {
        let mut changed = batch.as_bytes().to_vec();
        changed[bit / 8] ^= 1 << (bit % 8);
        let expected = General::decode::<Part>(&changed).is_ok();
        let valid = codec
            .index_frame_into(&changed, &mut offset, &limits)
            .is_ok();
        assert_eq!(valid, expected, "bit {bit}");
        if !valid {
            assert!(offset.is_empty());
        }
        assert_eq!(codec.prepare_owned_frame(changed, limits).is_ok(), expected);
    }
    let mut frame = batch.as_bytes().to_vec();
    for constraint in [
        Limits {
            max_row_storage: 15,
            ..limits
        },
        Limits {
            max_value_bytes: 1,
            ..limits
        },
        Limits {
            max_rows: 3,
            ..limits
        },
        Limits {
            max_frame_bytes: frame.len() - 1,
            ..limits
        },
    ] {
        offset.push(33);
        assert!(codec
            .index_frame_into(&frame, &mut offset, &constraint)
            .is_err());
        assert!(offset.is_empty());
        assert!(codec
            .prepare_owned_frame(frame.clone(), constraint)
            .is_err());
    }
    frame.extend_from_slice(&[0; 7]);
    assert!(codec
        .index_frame_into(&frame, &mut offset, &limits)
        .is_err());
    assert!(offset.is_empty());
    frame.truncate(batch.as_bytes().len());
    let accepted = codec
        .index_frame_into(&frame, &mut offset, &limits)
        .unwrap();
    accepted
        .select_range(0..accepted.len())
        .unwrap()
        .write_into(&mut out)
        .unwrap();
    assert_eq!(out, frame);
}

#[test]
fn consecutive_endpoints_never_skip_interior_positions_or_wrap() {
    let mut rows = fixture();
    for _ in 0..7 {
        rows.extend(fixture());
    }
    let raw = General::encode(&rows).unwrap();
    let index = General::index::<Part>(&raw).unwrap();
    let batch = General::prepare(&rows).unwrap();
    let mut indices = (2..29).collect::<Vec<_>>();
    for j in 1..indices.len() - 1 {
        let was = indices[j];
        for bad in [rows.len(), usize::MAX] {
            indices[j] = bad;
            assert!(batch.select(&indices).is_err());
            assert!(index.select(&indices).is_err());
        }
        indices[j] = 0;
        let expected = indices
            .iter()
            .map(|&pos| fixture().remove(pos % 4))
            .collect::<Vec<_>>();
        let wire = General::encode(&expected).unwrap();
        let mut output = Vec::new();
        batch.copy_selected_into(&indices, &mut output).unwrap();
        assert_eq!(output, wire);
        assert!(batch
            .replaced(&indices, &General::prepare(&expected).unwrap())
            .is_err());
        indices[j] = was;
    }
    assert_eq!(
        batch
            .select(&indices)
            .unwrap()
            .segments()
            .filter(|s| s.frame_offset.is_some())
            .count(),
        1
    );
    indices[0] = usize::MAX;
    assert!(batch.select(&indices).is_err());
    assert!(index.select(&indices).is_err());
}

#[cfg(feature = "delta")]
#[test]
fn prepared_deltas_map_authorized_source_rows_to_distinct_targets() {
    use custom_serializer::{Checkpoint, Delta, Snapshot};

    let source = fixture();
    let batch = General::prepare(&source).unwrap();
    let index = General::index::<Part>(batch.as_bytes()).unwrap();
    let base = Checkpoint {
        stream: u64::MAX,
        revision: u64::MAX - 1,
        count: 4,
    };
    let mut storage = vec![0xfe; 1024];
    for (from, to) in [
        (&[][..], &[][..]),
        (&[2], &[1]),
        (&[2, 0, 2], &[0, 1, 3]),
        (&[3, 2, 1, 0], &[0, 1, 2, 3]),
    ] {
        let changes = from
            .iter()
            .zip(to)
            .map(|(&i, &j)| (j, fixture().remove(i)))
            .collect::<Vec<_>>();
        let expected = Delta::encode_changes(base, u64::MAX, &changes).unwrap();
        for selected in [batch.select(from).unwrap(), index.select(from).unwrap()] {
            let delta = selected.delta(base, u64::MAX, to).unwrap();
            assert_eq!(delta.byte_len(), expected.len());
            let mut exact = vec![0xee; expected.len() + 1];
            assert!(delta.write_exact(&mut exact).is_err());
            assert!(delta.write_exact(&mut exact[2..]).is_err());
            assert!(exact.iter().all(|&b| b == 0xee));
            delta.write_exact(&mut exact[1..]).unwrap();
            assert_eq!(&exact[1..], expected);
            delta.write_into(&mut storage).unwrap();
            assert_eq!(storage, expected);
            let mut prior = Snapshot::new(base.stream, base.revision, fixture());
            assert_eq!(prior.apply(&storage).unwrap(), from.len());
            for &(pos, ref row) in &changes {
                assert_eq!(&prior.rows()[pos], row);
            }
        }
    }
}

#[cfg(feature = "delta")]
#[test]
fn prepared_deltas_preflight_the_entire_message() {
    use custom_serializer::Checkpoint;
    let source = fixture();
    let batch = General::prepare(&source).unwrap();
    let base = Checkpoint {
        stream: 111,
        revision: 7,
        count: 4,
    };
    let patch = || batch.select_range(1..3).unwrap();
    for bad in [
        &[][..],
        &[0],
        &[0, 1, 2],
        &[1, 1],
        &[1, 0],
        &[0, 4],
        &[0, usize::MAX],
    ] {
        assert!(patch().delta(base, 8, bad).is_err());
    }
    assert!(patch().delta(base, 7, &[0, 3]).is_err());
    assert!(patch().delta(base, 5, &[0, 3]).is_err());
    assert!(patch()
        .snapshot(111, 8)
        .unwrap()
        .delta(base, 9, &[0, 3])
        .is_err());
    #[cfg(feature = "compact")]
    assert!(custom_serializer::Compact::prepare(&source)
        .unwrap()
        .select_range(1..3)
        .unwrap()
        .delta(base, 8, &[0, 3])
        .is_err());
    let n = patch().delta(base, 8, &[0, 3]).unwrap().byte_len();
    for bytes in [n - 1, n] {
        let limits = Limits {
            max_rows: 4,
            max_cells: 16,
            max_frame_bytes: bytes,
            ..Limits::default()
        };
        let subset = General::prepare_with_limits(&source[1..3], limits).unwrap();
        let get = || subset.select_range(0..2).unwrap();
        assert_eq!(get().delta(base, 8, &[0, 3]).is_ok(), bytes == n);
        assert!(get()
            .delta(Checkpoint { count: 5, ..base }, 8, &[0, 3])
            .is_err());
    }
}

fn fixture() -> Vec<Part<'static>> {
    vec![
        Part {
            code: "A",
            qty: 0,
            label: Presence::Missing,
            ready: true,
        },
        Part {
            code: "Ж-12",
            qty: i64::MIN,
            label: Presence::Null,
            ready: false,
        },
        Part {
            code: "",
            qty: 72,
            label: Presence::Value("Ø"),
            ready: true,
        },
        Part {
            code: "⚙",
            qty: 1 << 55,
            label: Presence::Value(""),
            ready: false,
        },
    ]
}

fn check<'a>(
    raw: &'a [u8],
    index: RowIndex<'a, Part<'a>>,
    encode: impl Fn(&[Part<'_>]) -> Vec<u8>,
) {
    let rows = fixture();
    let mut spare = Vec::with_capacity(raw.len());
    for positions in [&[][..], &[2, 0, 1, 2, 0], &[3, 2, 1, 0], &[0, 1, 3]] {
        index.copy_selected_into(positions, &mut spare).unwrap();
        let expected = positions
            .iter()
            .map(|&i| fixture().remove(i))
            .collect::<Vec<_>>();
        assert_eq!(spare, encode(&expected));
        let selected = index.select(positions).unwrap();
        let mut exact = vec![0xa5; selected.byte_len()];
        assert!(selected.write_exact(&mut exact[1..]).is_err());
        assert!(exact.iter().all(|b| *b == 0xa5));
        selected.write_exact(&mut exact).unwrap();
        assert_eq!(exact, spare);
        let segments: Vec<u8> = selected
            .segments()
            .flat_map(|part| part.bytes.iter().copied())
            .collect();
        assert_eq!(segments, spare);
    }
    for invalid in [rows.len(), usize::MAX] {
        assert!(index.copy_selected_into(&[0, invalid], &mut spare).is_err());
        assert!(spare.is_empty());
        index.copy_selected_into(&[2], &mut spare).unwrap();
        assert_eq!(spare, encode(&rows[2..3]));
    }
    for i in 0..=rows.len() {
        for j in i..=rows.len() {
            index.copy_range_into(i..j, &mut spare).unwrap();
            assert_eq!(spare, encode(&rows[i..j]));
            let range = index.select_range(i..j).unwrap();
            let mut exact = vec![0; range.byte_len()];
            range.write_exact(&mut exact).unwrap();
            assert_eq!(exact, spare);
            assert_eq!(
                range
                    .segments()
                    .filter(|s| s.frame_offset.is_some())
                    .count(),
                usize::from(i != j)
            );
        }
    }
    assert!(index
        .select_range(std::ops::Range { start: 2, end: 1 })
        .is_err());
    assert!(index.select_range(0..usize::MAX).is_err());
    let part = index.get(1).unwrap().unwrap();
    assert!(raw.as_ptr_range().contains(&part.code.as_ptr()));
    for (actual, expected) in index.iter().rev().zip(rows.iter().rev()) {
        assert_eq!(actual.unwrap(), *expected);
    }
}

macro_rules! exercise {
    ($codec:ty,$name:ident) => {
        #[test]
        fn $name() {
            let mut raw = <$codec>::encode(&fixture()).unwrap();
            let batch = <$codec>::prepare(&fixture()).unwrap();
            assert_eq!(batch.as_bytes(), raw);
            assert_eq!(batch.len(), 4);
            assert!(batch.select_range(2..5).is_err());
            let selected = batch.select_range(1..4).unwrap();
            let mut exact = vec![0; selected.byte_len()];
            selected.write_exact(&mut exact).unwrap();
            assert_eq!(exact, <$codec>::encode(&fixture()[1..4]).unwrap());
            // Position deltas preserve the original order and row count.
            // Every subset exercises a different run of unchanged rows.
            for mask in 0..16 {
                let positions = (0..4).filter(|i| mask & (1 << i) != 0).collect::<Vec<_>>();
                let mut expected = fixture();
                let changes = positions
                    .iter()
                    .map(|&i| {
                        expected[i] = fixture().remove(3 - i);
                        fixture().remove(3 - i)
                    })
                    .collect::<Vec<_>>();
                let patch = <$codec>::prepare(&changes).unwrap();
                let next = batch.replaced(&positions, &patch).unwrap();
                assert_eq!(next.as_bytes(), <$codec>::encode(&expected).unwrap());
                let mut owned = <$codec>::prepare(&fixture()).unwrap();
                owned.replace_in_place(&positions, &patch).unwrap();
                assert_eq!(owned.as_bytes(), next.as_bytes());
                let mut reply = Vec::new();
                owned.copy_selected_into(&positions, &mut reply).unwrap();
                assert_eq!(reply, patch.as_bytes());
                next.copy_selected_into(&positions, &mut reply).unwrap();
                assert_eq!(reply, patch.as_bytes());
                assert_eq!(batch.as_bytes(), raw);
            }
            // Boolean changes have identical wire sizes in either layout.
            let mut owned = <$codec>::prepare(&fixture()).unwrap();
            let address = owned.as_bytes().as_ptr();
            let mut expected = fixture();
            for positions in [&[0, 1, 3][..], &[1], &[0, 2], &[0, 1, 2, 3], &[]] {
                let changes = positions
                    .iter()
                    .map(|&i| {
                        expected[i].ready = !expected[i].ready;
                        let mut changed = fixture().remove(i);
                        changed.ready = expected[i].ready;
                        changed
                    })
                    .collect::<Vec<_>>();
                let patch = <$codec>::prepare(&changes).unwrap();
                owned.replace_in_place(positions, &patch).unwrap();
                assert_eq!(owned.as_bytes().as_ptr(), address);
                assert_eq!(owned.as_bytes(), <$codec>::encode(&expected).unwrap());
            }
            let mut out = Vec::new();
            batch.copy_selected_into(&[3, 1, 1], &mut out).unwrap();
            let expected = [
                fixture().remove(3),
                fixture().remove(1),
                fixture().remove(1),
            ];
            assert_eq!(out, <$codec>::encode(&expected).unwrap());
            let selected = batch.select(&[3, 1, 1]).unwrap();
            assert_eq!(selected.byte_len(), out.len());
            let mut bytes = vec![0; out.len() + 1];
            assert!(selected.write_exact(&mut bytes).is_err());
            assert!(bytes.iter().all(|b| *b == 0));
            selected.write_exact(&mut bytes[1..]).unwrap();
            assert_eq!(bytes[1..], out);
            #[cfg(feature = "delta")]
            {
                let snapshot = selected.snapshot(u64::MAX, 98765).unwrap();
                assert_eq!(snapshot.byte_len(), out.len() + 20);
                bytes.resize(snapshot.byte_len(), 0);
                snapshot.write_exact(&mut bytes).unwrap();
                batch
                    .copy_snapshot_into(u64::MAX, 98765, &[3, 1, 1], &mut out)
                    .unwrap();
                assert_eq!(bytes, out);
            }
            batch.copy_range_into(1..3, &mut out).unwrap();
            assert_eq!(out, <$codec>::encode(&fixture()[1..3]).unwrap());
            let tiny = Limits {
                max_row_storage: 15,
                ..Limits::default()
            };
            assert!(<$codec>::prepare_with_limits(&fixture(), tiny).is_err());
            assert!(<$codec>::prepare::<Part>(&[]).unwrap().is_empty());
            check(&raw, <$codec>::index::<Part>(&raw).unwrap(), |rows| {
                <$codec>::encode(rows).unwrap()
            });
            let limits = Limits {
                max_value_bytes: 1,
                ..Limits::default()
            };
            assert!(<$codec>::index_with_limits::<Part>(&raw, limits).is_err());
            for n in 0..raw.len() {
                assert!(<$codec>::index::<Part>(&raw[..n]).is_err());
            }
            *raw.last_mut().unwrap() = 2;
            assert!(<$codec>::index::<Part>(&raw).is_err());
        }
    };
}
exercise!(General, general);

// Changing one record can move runs in opposite directions on either side
// of a later edit. Vary the pattern through several successive revisions.
#[test]
fn exclusive_changes_do_not_replace_a_sufficient_allocation_or_damage_untouched_runs() {
    let labels = ["x", "tiny", "漢字", "", "Ø-longer", "⚙⚙⚙⚙"];
    let make = |i: usize, g: usize| Part {
        code: ["AA", "BB", "CC"][i % 3],
        qty: (i as i64 - 21) * (g as i64 + 1),
        label: Presence::Value(labels[g % labels.len()]),
        ready: g % 3 != 0,
    };
    macro_rules! cycle {
        ($codec:ty) => {{
            let mut versions = (0..53).map(|i| i % 6).collect::<Vec<_>>();
            let initial = versions
                .iter()
                .enumerate()
                .map(|(i, &g)| make(i, g))
                .collect::<Vec<_>>();
            let mut current = <$codec>::prepare(&initial).unwrap();
            let mut seed = 593u32;
            let mut out = Vec::new();
            for round in 0..256 {
                let mut positions = Vec::new();
                let mut edited = Vec::new();
                for (i, version) in versions.iter_mut().enumerate() {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    if round < 2 || (seed >> 24) as usize <= round {
                        let g = if round == 0 {
                            5
                        } else if round == 1 {
                            3
                        } else {
                            (seed >> 8) as usize % 256
                        };
                        *version = g;
                        positions.push(i);
                        edited.push(make(i, g));
                    }
                }
                let patch = <$codec>::prepare(&edited).unwrap();
                let expected =
                    <$codec>::encode_iter(versions.iter().enumerate().map(|(i, &g)| make(i, g)))
                        .unwrap();
                let before = current.as_bytes().as_ptr();
                let fits = expected.len() <= current.as_bytes().len();
                current.replace_in_place(&positions, &patch).unwrap();
                if fits {
                    assert_eq!(current.as_bytes().as_ptr(), before, "round {round}");
                }
                assert_eq!(current.as_bytes(), expected, "round {round}");
                current.copy_selected_into(&positions, &mut out).unwrap();
                assert_eq!(out, patch.as_bytes());
                let reversed = (0..versions.len()).rev().collect::<Vec<_>>();
                current.copy_selected_into(&reversed, &mut out).unwrap();
                assert_eq!(
                    out,
                    <$codec>::encode_iter(reversed.iter().map(|&i| make(i, versions[i]))).unwrap()
                );
            }
        }};
    }
    cycle!(General);
    #[cfg(feature = "compact")]
    cycle!(custom_serializer::Compact);
}

#[test]
fn replacement_rejects_incompatible_batches_and_preserves_both_inputs() {
    use custom_serializer::Error;
    let rows = fixture();
    let mut base = General::prepare(&rows).unwrap();
    let changes = General::prepare(&rows[..2]).unwrap();
    for positions in [
        &[2, 0][..],
        &[0, 0],
        &[1],
        &[1, 2, 3],
        &[0, 4],
        &[0, usize::MAX],
    ] {
        assert!(base.replaced(positions, &changes).is_err());
        assert!(base.replace_in_place(positions, &changes).is_err());
        assert_eq!(base.as_bytes(), General::encode(&rows).unwrap());
    }
    #[derive(Record)]
    #[record(id = 32, version = 4)]
    struct Retagged<'a> {
        #[field(id = 1, max_len = 33)]
        code: &'a str,
        #[field(id = 2)]
        qty: i64,
        #[field(id = 3, max_len = 12)]
        label: Presence<&'a str>,
        #[field(id = 4)]
        ready: bool,
    }
    let alternate = General::prepare::<Retagged>(&[]).unwrap();
    assert_eq!(
        base.replace_in_place(&[], &alternate),
        Err(Error::SchemaMismatch)
    );
    assert!(matches!(
        base.replaced(&[], &alternate),
        Err(Error::SchemaMismatch)
    ));
    #[cfg(feature = "compact")]
    assert!(matches!(
        base.replaced(
            &[0, 1],
            &custom_serializer::Compact::prepare(&rows[..2]).unwrap()
        ),
        Err(Error::LayoutMismatch)
    ));
    let limits = Limits {
        max_frame_bytes: base.as_bytes().len(),
        ..Limits::default()
    };
    let mut bounded = General::prepare_with_limits(&rows, limits).unwrap();
    assert!(bounded.replaced(&[0, 1], &changes).is_err());
    assert!(bounded.replace_in_place(&[0, 1], &changes).is_err());
    let larger = General::prepare_with_limits(&rows[1..2], limits).unwrap();
    assert_eq!(
        bounded.replace_in_place(&[0], &larger),
        Err(Error::Limit("frame bytes"))
    );
    assert!(matches!(
        bounded.replaced(&[0], &larger),
        Err(Error::Limit("frame bytes"))
    ));
    assert_eq!(bounded.as_bytes(), base.as_bytes());
    assert_eq!(changes.as_bytes(), General::encode(&rows[..2]).unwrap());
    let recovered = bounded.replaced(&[1], &larger).unwrap();
    assert_eq!(recovered.as_bytes(), base.as_bytes());
}

#[cfg(feature = "delta")]
#[test]
fn a_segmented_snapshot_borrows_only_the_selected_row_runs() {
    use custom_serializer::{Layout, Snapshot};
    let batch = General::prepare(&fixture()).unwrap();
    let selected = batch
        .select(&[3, 0, 1, 1])
        .unwrap()
        .snapshot(389, 27)
        .unwrap();
    let mut ranges = Vec::new();
    let mut stream = Vec::new();
    for part in selected.segments() {
        if let Some(at) = part.frame_offset {
            let original = &batch.as_bytes()[at..at + part.bytes.len()];
            assert!(std::ptr::eq(original, part.bytes));
            ranges.push(at..at + part.bytes.len());
        } else {
            assert!(ranges.is_empty());
        }
        stream.extend_from_slice(part.bytes);
    }
    assert_eq!(ranges.len(), 3);
    assert_eq!(ranges[0].end, batch.as_bytes().len());
    assert_eq!(ranges[1].end, ranges[2].end);
    assert!(ranges[1].start < ranges[2].start && ranges[2].end < ranges[0].start);
    let rows = vec![
        fixture().remove(3),
        fixture().remove(0),
        fixture().remove(1),
        fixture().remove(1),
    ];
    assert_eq!(
        stream,
        Snapshot::new(389, 27, rows)
            .encode(Layout::General)
            .unwrap()
    );
}

#[cfg(all(feature = "bindings", feature = "delta"))]
#[test]
fn template_can_prepare_and_relay_an_owned_checked_snapshot() {
    use custom_serializer::{Error, Layout, Snapshot, Template, Value};
    let schema = General::encode::<Part>(&[]).unwrap();
    let template = Template::from_bytes(&schema).unwrap();
    let parts = fixture();
    let prepared = template
        .try_prepare(parts.len(), Limits::portable(), |i, cells| {
            let part = &parts[i];
            cells.push(Value::Text(part.code))?;
            cells.push(Value::I64(part.qty))?;
            cells.push(match part.label {
                Presence::Missing => Value::Missing,
                Presence::Null => Value::Null,
                Presence::Value(text) => Value::Text(text),
            })?;
            cells.push(Value::Bool(part.ready))
        })
        .unwrap();
    drop(parts);
    let mut out = Vec::new();
    prepared
        .copy_snapshot_into(4, 2, &[3, 0], &mut out)
        .unwrap();
    let expected = Snapshot::new(4, 2, vec![fixture().remove(3), fixture().remove(0)]);
    assert_eq!(out, expected.encode(Layout::General).unwrap());
    assert!(template
        .try_prepare(1, Limits::default(), |_, _| Ok::<_, Error>(()))
        .is_err());
    assert!(template
        .try_prepare(usize::MAX, Limits::default(), |_, _| Ok::<_, Error>(()))
        .is_err());
}
#[cfg(feature = "compact")]
exercise!(custom_serializer::Compact, compact);

#[cfg(feature = "delta")]
#[test]
fn selection_charges_repeated_rows_and_the_complete_snapshot_to_the_source_limits() {
    use custom_serializer::{Error, Layout, Snapshot};

    let rows = fixture();
    let frame = General::encode(&rows).unwrap();
    let expected = Snapshot::new(
        11,
        u64::MAX,
        vec![
            fixture().remove(3),
            fixture().remove(2),
            fixture().remove(1),
        ],
    )
    .encode(Layout::General)
    .unwrap();
    let mut out = vec![9];
    let open = |max_frame_bytes| {
        General::index_with_limits::<Part>(
            &frame,
            Limits {
                max_frame_bytes,
                max_rows: 5,
                max_cells: 16,
                ..Limits::default()
            },
        )
        .unwrap()
    };
    let index = open(expected.len());
    index
        .copy_snapshot_into(11, u64::MAX, &[3, 2, 1], &mut out)
        .unwrap();
    assert_eq!(out, expected);
    let limited = open(expected.len() - 1);
    assert_eq!(
        limited.copy_snapshot_into(11, 2, &[3, 2, 1], &mut out),
        Err(Error::Limit("frame bytes"))
    );
    assert!(out.is_empty());
    assert_eq!(
        index.copy_selected_into(&[1; 5], &mut out),
        Err(Error::Limit("cell count"))
    );
    assert_eq!(
        index.copy_selected_into(&[0; 6], &mut out),
        Err(Error::Limit("row count"))
    );
    assert_eq!(
        open(frame.len()).copy_selected_into(&[3; 4], &mut out),
        Err(Error::Limit("frame bytes"))
    );
    assert!(out.is_empty());
}

#[test]
fn prepared_records_borrow_the_stored_bytes_and_check_the_requested_schema() {
    use custom_serializer::Error;
    #[derive(Record)]
    #[record(id = 32, version = 4)]
    struct Incompatible {
        #[field(id = 1)]
        quantity: i64,
    }
    fn check_batch(batch: custom_serializer::PreparedBatch) {
        let mut iter = batch.records::<Part<'_>>().unwrap();
        assert_eq!(iter.len(), 4);
        let second = iter.nth(1).unwrap().unwrap();
        assert_eq!(second.code, "Ж-12");
        assert_eq!(second.qty, i64::MIN);
        assert!(batch
            .as_bytes()
            .as_ptr_range()
            .contains(&second.code.as_ptr()));
        assert_eq!(
            iter.next_back().unwrap().unwrap().label,
            Presence::Value("")
        );
        assert_eq!(iter.next().unwrap().unwrap().label, Presence::Value("Ø"));
        assert!(iter.next().is_none());
        assert!(matches!(
            batch.records::<Incompatible>(),
            Err(Error::SchemaMismatch)
        ));
    }

    check_batch(General::prepare(&fixture()).unwrap());
    #[cfg(feature = "compact")]
    check_batch(custom_serializer::Compact::prepare(&fixture()).unwrap());

    let limits = Limits {
        max_row_storage: 16,
        ..Limits::portable()
    };
    let encoded = General::prepare_with_limits(&fixture(), limits).unwrap();
    assert!(matches!(
        encoded.records::<Part<'_>>(),
        Err(Error::Limit("row storage"))
    ));
    let empty = General::prepare_with_limits::<Part<'_>>(
        &[],
        Limits {
            max_row_storage: 0,
            ..limits
        },
    )
    .unwrap();
    assert_eq!(empty.records::<Part<'_>>().unwrap().len(), 0);
    assert!(matches!(
        empty.records::<Incompatible>(),
        Err(Error::SchemaMismatch)
    ));
}
