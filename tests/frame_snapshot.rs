#![cfg(all(feature = "bindings", feature = "delta", feature = "derive"))]

use custom_serializer::{Checkpoint, Error, General, Layout, Limits, Record, Snapshot, Template};

#[derive(Record, Clone, Debug, PartialEq)]
#[record(id = 673, version = 1)]
struct Line<'a> {
    #[field(id = 1)]
    key: u64,
    #[field(id = 2, max_len = 96)]
    description: Option<&'a str>,
    #[field(id = 3)]
    amount: f64,
}

fn lines() -> Vec<Line<'static>> {
    vec![
        Line {
            key: u64::MAX,
            description: Some("Møtrik"),
            amount: -0.0,
        },
        Line {
            key: 903,
            description: None,
            amount: 4.5,
        },
        Line {
            key: 905,
            description: Some(""),
            amount: 20.,
        },
    ]
}

fn template() -> Template {
    Template::from_bytes(&General::encode::<Line<'_>>(&[]).unwrap()).unwrap()
}

#[test]
fn a_checked_frame_retains_every_byte_and_borrows_only_the_rows_read() {
    let source = Snapshot::new(62, 19, lines());
    let mut data = source.encode(Layout::General).unwrap();
    let expected = data.clone();
    let schema = template();
    let caps = Limits::portable();
    let live = schema.open_snapshot(62, &data, caps).unwrap();
    data.fill(0);
    assert_eq!(
        live.checkpoint(),
        Checkpoint {
            stream: 62,
            revision: 19,
            count: 3
        }
    );
    let mut output = Vec::new();
    live.message().unwrap().write_into(&mut output).unwrap();
    assert_eq!(output, expected);
    assert_eq!(live.batch().as_bytes(), &expected[20..]);
    let mut rows = live.batch().records::<Line<'_>>().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows.next_back().unwrap().unwrap(), lines()[2]);
    let first = rows.next().unwrap().unwrap();
    assert_eq!(first.amount.to_bits(), (-0.0_f64).to_bits());
    assert!(live
        .batch()
        .as_bytes()
        .as_ptr_range()
        .contains(&first.description.unwrap().as_ptr()));
    assert_eq!(rows.next().unwrap().unwrap().description, None);
    assert!(rows.next().is_none());

    for n in 0..expected.len() {
        assert!(schema.open_snapshot(62, &expected[..n], caps).is_err());
    }
    assert!(matches!(
        schema.open_snapshot(63, &expected, caps),
        Err(Error::SnapshotMismatch)
    ));
    let small = Limits {
        max_frame_bytes: expected.len() - 1,
        ..caps
    };
    assert!(matches!(
        schema.open_snapshot(62, &expected, small),
        Err(Error::Limit("frame bytes"))
    ));
    let small = Limits {
        max_row_storage: 11,
        ..caps
    };
    assert!(matches!(
        schema.open_snapshot(62, &expected, small),
        Err(Error::Limit("row storage"))
    ));
}

#[test]
fn sparse_revisions_are_atomic_and_expose_only_the_requested_conversions() {
    use custom_serializer::{Delta, Refresh};
    let source = Snapshot::new(62, 19, lines());
    let initial = source.encode(Layout::General).unwrap();
    let schema = template();
    let mut live = schema
        .open_snapshot(62, &initial, Limits::portable())
        .unwrap();
    let mut next = lines();
    next[0].amount = 0.0;
    next[2].description = Some("Ω ☃");
    let patch = Delta::encode(&source, 25, &next).unwrap();
    let mut written = Vec::new();
    let target = Snapshot::new(62, 25, next);
    let mut calls = 0;
    let result = live.refresh_checked(&patch, |pending| {
        calls += 1;
        assert_eq!(pending.before().checkpoint(), source.checkpoint());
        assert_eq!(pending.target(), target.checkpoint());
        assert_eq!(pending.kind(), Refresh::Delta(2));
        let mut changed = pending.changes::<Line<'_>>()?;
        assert_eq!(changed.len(), 2);
        let (i, old, new) = changed.next_back().unwrap()?;
        assert_eq!(
            (i, old.description, new.description),
            (2, Some(""), Some("Ω ☃"))
        );
        let (i, old, new) = changed.next().unwrap()?;
        assert_eq!(
            (i, old.amount.to_bits(), new.amount.to_bits()),
            (0, 1 << 63, 0)
        );
        Err(Error::Invalid("access changed"))
    });
    assert_eq!(calls, 1);
    assert_eq!(result, Err(Error::Invalid("access changed")));
    assert_eq!(live.checkpoint(), source.checkpoint());
    live.message().unwrap().write_into(&mut written).unwrap();
    assert_eq!(written, initial);

    let applied = live.refresh_checked(&patch, |pending| {
        for change in pending.changes::<Line<'_>>()? {
            let (i, old, new) = change?;
            assert_eq!(old.key, new.key);
            assert_eq!(old.key, source.rows()[i].key);
        }
        Ok(())
    });
    assert_eq!(applied, Ok(Refresh::Delta(2)));
    assert_eq!(live.checkpoint(), target.checkpoint());
    live.message().unwrap().write_into(&mut written).unwrap();
    assert_eq!(written, target.encode(Layout::General).unwrap());
    assert_eq!(
        live.refresh_checked(&patch, |_| panic!("replay")),
        Err(Error::SnapshotMismatch)
    );
}

#[test]
fn complete_recovery_keeps_the_stream_schema_and_row_count() {
    use custom_serializer::{Delta, Refresh};
    let source = Snapshot::new(62, 19, lines());
    let initial = source.encode(Layout::General).unwrap();
    let schema = template();
    let mut live = schema
        .open_snapshot(62, &initial, Limits::portable())
        .unwrap();
    let mut rows = lines();
    rows[1].description = Some("Δ");
    rows[1].amount += 0.125;
    let target = Snapshot::new(62, 30, rows);
    let full = target.encode(Layout::General).unwrap();
    let stale = Delta::encode(&source, 23, target.rows()).unwrap();
    let mut wrong_schema = full.clone();
    wrong_schema[28] ^= 1;
    let mut invalid = full.clone();
    let end = invalid.len();
    invalid[end - 8..].copy_from_slice(&f64::INFINITY.to_le_bytes());
    let mut rejected = vec![
        initial.clone(),
        wrong_schema,
        invalid,
        Snapshot::new(61, 30, lines())
            .encode(Layout::General)
            .unwrap(),
        Snapshot::new(62, 30, lines()[..2].to_vec())
            .encode(Layout::General)
            .unwrap(),
    ];
    for layout in [Layout::Fixed, Layout::Columnar, Layout::Compact] {
        if layout.enabled() {
            rejected.push(target.encode(layout).unwrap());
        }
    }
    for packet in &rejected {
        assert!(live
            .refresh_checked(packet, |_| panic!("invalid candidate"))
            .is_err());
    }
    let refused = live.refresh_checked(&full, |pending| {
        assert_eq!(pending.kind(), Refresh::Full);
        assert_eq!(pending.target(), target.checkpoint());
        let mut differences = 0;
        for change in pending.changes::<Line<'_>>()? {
            let (pos, a, b) = change?;
            assert_eq!(a.key, b.key);
            assert_eq!(a, source.rows()[pos]);
            assert_eq!(b, target.rows()[pos]);
            differences += usize::from(a != b);
        }
        assert_eq!(differences, 1);
        Err(Error::Invalid("revoked"))
    });
    assert_eq!(refused, Err(Error::Invalid("revoked")));
    assert_eq!(live.batch().as_bytes(), &initial[20..]);
    assert_eq!(live.checkpoint(), source.checkpoint());
    assert_eq!(live.refresh_checked(&full, |_| Ok(())), Ok(Refresh::Full));
    assert_eq!(
        live.refresh_checked(&stale, |_| panic!("base expired")),
        Err(Error::SnapshotMismatch)
    );
    let unchanged = Delta::encode_changes::<Line<'_>>(target.checkpoint(), 42, &[]).unwrap();
    let mut seen = false;
    assert_eq!(
        live.refresh_checked(&unchanged, |pending| {
            assert_eq!(pending.kind(), Refresh::Delta(0));
            assert_eq!(pending.changes::<Line<'_>>()?.len(), 0);
            seen = true;
            Ok(())
        }),
        Ok(Refresh::Delta(0))
    );
    assert!(seen);
    assert_eq!(live.checkpoint().revision, 42);
    assert_eq!(live.batch().as_bytes(), &full[20..]);
}

#[test]
fn growth_checks_the_final_snapshot_length_and_never_advances_after_failure() {
    use custom_serializer::Delta;
    let mut rows = lines();
    rows[0].description =
        Some("a long but valid description to make a later update smaller than its base");
    let base = Snapshot::new(62, 7, rows);
    let start = base.encode(Layout::General).unwrap();
    let schema = template();
    let mut target = base.rows().to_vec();
    target[1].description = Some("x");
    let delta = Delta::encode(&base, 8, &target).unwrap();
    assert!(delta.len() < start.len());
    let limits = Limits {
        max_frame_bytes: start.len(),
        ..Limits::portable()
    };
    let mut state = schema.open_snapshot(62, &start, limits).unwrap();
    assert_eq!(
        state.refresh_checked(&delta, |_| Ok(())),
        Err(Error::Limit("frame bytes"))
    );
    assert_eq!(state.checkpoint(), base.checkpoint());
    let mut out = Vec::new();
    state.message().unwrap().write_into(&mut out).unwrap();
    assert_eq!(out, start);
    target[0].description = None;
    let smaller = Delta::encode(&base, 10, &target).unwrap();
    state.refresh_checked(&smaller, |_| Ok(())).unwrap();
    state.message().unwrap().write_into(&mut out).unwrap();
    assert_eq!(
        out,
        Snapshot::new(62, 10, target)
            .encode(Layout::General)
            .unwrap()
    );
}

#[test]
fn malformed_updates_and_accepted_bytes_agree_with_the_typed_receiver() {
    use custom_serializer::Delta;
    let original = Snapshot::new(62, 7, lines());
    let start = original.encode(Layout::General).unwrap();
    let mut rows = lines();
    rows[0].description = Some("ç");
    rows[2].amount = -37.25;
    let schema = template();
    let limits = Limits::portable();
    let validate = |candidate: &[u8]| {
        let mut direct = original.clone();
        let mut relay = schema.open_snapshot(62, &start, limits).unwrap();
        let a = direct.refresh_checked(candidate, &mut Vec::new(), limits, |_| Ok(()));
        let mut visited = 0;
        let b = relay.refresh_checked(candidate, |pending| {
            visited += 1;
            for change in pending.changes::<Line<'_>>()? {
                change?;
            }
            Ok(())
        });
        assert_eq!(a.ok(), b.ok());
        assert_eq!(
            visited,
            usize::from(direct.revision() != original.revision())
        );
        let mut output = Vec::new();
        relay.message().unwrap().write_into(&mut output).unwrap();
        assert_eq!(output, direct.encode(Layout::General).unwrap());
        assert_eq!(relay.checkpoint(), direct.checkpoint());
    };
    let delta = Delta::encode(&original, 8, &rows).unwrap();
    let full = Snapshot::new(62, 8, rows).encode(Layout::General).unwrap();
    for mut packet in [delta, full] {
        validate(&packet);
        for end in 0..packet.len() {
            validate(&packet[..end]);
            for bit in 0..8 {
                packet[end] ^= 1 << bit;
                validate(&packet);
                packet[end] ^= 1 << bit;
            }
        }
    }
}
