#![cfg(all(feature = "derive", feature = "delta"))]
use custom_serializer::{Layout, Record, Snapshot};

#[derive(Debug, Record, PartialEq, Clone)]
#[record(id = 9, version = 1)]
struct Item {
    #[field(id = 2, max_len = 10)]
    code: String,
    #[field(id = 9)]
    ready: bool,
}

fn page(revision: u64) -> Snapshot<Item> {
    Snapshot::new(
        12,
        revision,
        vec![
            Item {
                code: format!("A{revision}"),
                ready: revision % 2 == 0,
            },
            Item {
                code: "Ω".into(),
                ready: true,
            },
        ],
    )
}

#[test]
fn complete_snapshot_wraps_a_standard_frame_in_every_layout() {
    let first = page(4);
    for layout in [
        Layout::General,
        Layout::Fixed,
        Layout::Compact,
        Layout::Columnar,
    ] {
        if !layout.enabled() {
            continue;
        }
        let packet = first.encode(layout).unwrap();
        assert_eq!(
            &packet[..20],
            &[67, 83, 83, 49, 12, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(&packet[20..], layout.encode(first.rows()).unwrap());
        assert_eq!(Snapshot::decode(12, &packet).unwrap(), first);
        assert!(Snapshot::<Item>::decode(77, &packet).is_err());
        for end in 0..packet.len() {
            assert!(Snapshot::<Item>::decode(12, &packet[..end]).is_err());
        }
    }
}

#[test]
fn a_missed_delta_leaves_last_valid_rows_intact_until_complete_recovery() {
    use custom_serializer::{Delta, Error, Limits, Refresh};
    let mut current = page(2);
    let next = page(4);
    let missed = Delta::encode(&page(3), 4, next.rows()).unwrap();
    assert_eq!(current.refresh(&missed), Err(Error::SnapshotMismatch));
    assert_eq!(current, page(2));
    let full = next.encode(Layout::General).unwrap();
    let mut spare = Vec::new();
    assert_eq!(
        current.refresh_reusing(&full, &mut spare, Limits::default()),
        Ok(Refresh::Full)
    );
    assert_eq!(current, next);
    assert_eq!(spare, page(2).rows());
    assert_eq!(current.refresh(&full), Err(Error::SnapshotMismatch));

    let update = Delta::encode(&next, 5, page(5).rows()).unwrap();
    assert_eq!(current.refresh(&update), Ok(Refresh::Delta(1)));
    assert_eq!(current, page(5));
    assert_eq!(current.refresh(&update), Err(Error::SnapshotMismatch));
    assert_eq!(current.refresh(&full), Err(Error::SnapshotMismatch));
    assert_eq!(current, page(5));
}

#[test]
fn rejected_full_recoveries_leave_the_entire_cache_untouched() {
    use custom_serializer::Limits;
    let mut current = page(2);
    let good = page(3).encode(Layout::General).unwrap();
    let mut bad_value = good.clone();
    *bad_value.last_mut().unwrap() = 2;
    let mut bad_schema = good.clone();
    bad_schema[28] ^= 1;
    for rejected in [
        bad_value,
        bad_schema,
        page(1).encode(Layout::General).unwrap(),
        Snapshot::new(123, 3, page(3).into_rows())
            .encode(Layout::General)
            .unwrap(),
        Snapshot::new(12, 3, vec![page(3).rows()[0].clone()])
            .encode(Layout::General)
            .unwrap(),
        good[20..].to_vec(),
    ] {
        let mut spare = page(0).into_rows();
        assert!(current
            .refresh_reusing(&rejected, &mut spare, Limits::default())
            .is_err());
        assert!(spare.is_empty());
        assert_eq!(current, page(2));
    }
    let limits = Limits {
        max_frame_bytes: good.len() - 1,
        ..Limits::default()
    };
    let mut out = good.clone();
    assert!(page(3)
        .encode_into(Layout::General, &mut out, limits)
        .is_err());
    assert!(out.is_empty());
    assert!(Snapshot::<Item>::decode_with_limits(12, &good, limits).is_err());
    assert!(current
        .refresh_reusing(&good, &mut Vec::new(), limits)
        .is_err());
    assert_eq!(current, page(2));
}

#[test]
fn sender_budget_selects_a_delta_or_a_complete_recovery_without_changing_the_stream() {
    use custom_serializer::{Limits, Refresh};
    let make = |base: &Snapshot<Item>, next: &Snapshot<Item>, budget| {
        next.encode_since(base, budget, Layout::General, Limits::default())
    };
    let mut base = page(1);
    let next = page(2);
    assert_eq!(
        make(&base, &next, 0).unwrap(),
        next.encode(Layout::General).unwrap()
    );
    let sparse = make(&base, &next, 1).unwrap();
    assert_eq!(base.refresh(&sparse), Ok(Refresh::Delta(1)));
    assert_eq!(base, next);
    let same = Snapshot::new(12, 3, next.rows().to_vec());
    assert_eq!(
        base.refresh(&make(&base, &same, 0).unwrap()),
        Ok(Refresh::Delta(0))
    );
    assert!(make(&base, &next, 0).is_err());
    assert!(make(&base, &Snapshot::new(13, 5, next.into_rows()), 0).is_err());
}

#[test]
fn a_valid_delta_cannot_replace_the_selection_without_host_approval() {
    use custom_serializer::{Delta, Error, Limits, Refresh};
    let mut current = page(2);
    let mut spare = page(0).into_rows();
    let mut rows = current.rows().to_vec();
    rows[0].ready = false;
    rows[1].code = "Z".into();
    let packet = Delta::encode(&current, 4, &rows).unwrap();
    let mut inspected = vec![];
    let outcome = current.refresh_checked(&packet, &mut spare, Limits::portable(), |pending| {
        assert_eq!(pending.before(), &page(2));
        assert_eq!(pending.target(), page(4).checkpoint());
        assert_eq!(pending.kind(), Refresh::Delta(2));
        for (index, old, new) in pending.changes() {
            inspected.push(index);
            if old.code != new.code {
                return Err(Error::Invalid("selection key"));
            }
        }
        Ok(())
    });
    assert_eq!(outcome, Err(Error::Invalid("selection key")));
    assert_eq!(inspected, [0, 1]);
    assert_eq!(current, page(2));
    assert!(spare.is_empty());

    rows[1].code = "Ω".into();
    let retry = Delta::encode(&current, 4, &rows).unwrap();
    let committed = current.refresh_checked(&retry, &mut spare, Limits::portable(), |pending| {
        assert_eq!(pending.changes().len(), 1);
        assert!(pending.changes().all(|(_, a, b)| a.code == b.code));
        Ok(())
    });
    assert_eq!(committed, Ok(Refresh::Delta(1)));
    assert_eq!(spare, &page(2).rows()[..1]);
    assert_eq!(current, Snapshot::new(12, 4, rows));
}

#[test]
fn inspect_full_and_sparse_updates_only_after_complete_validation() {
    use custom_serializer::{Delta, Error, Limits, PendingRefresh, Refresh};
    let mut base = page(2);
    let mut revised = base.rows().to_vec();
    revised[1].ready = false;
    let next = Snapshot::new(12, 97, revised);
    let expected = next.checkpoint();
    let mut spare = Vec::new();
    let mut packets = vec![
        (
            Delta::encode(&base, 97, next.rows()).unwrap(),
            Refresh::Delta(1),
        ),
        (
            Delta::encode_known(&base, 97, next.rows(), &[0, 1]).unwrap(),
            Refresh::Delta(2),
        ),
    ];
    for layout in [
        Layout::General,
        Layout::Compact,
        Layout::Columnar,
        Layout::Fixed,
    ] {
        if layout.enabled() {
            packets.push((next.encode(layout).unwrap(), Refresh::Full));
        }
    }
    for (packet, kind) in packets {
        for stop in 0..packet.len() {
            let bad = &packet[..stop];
            assert!(base
                .refresh_checked(bad, &mut spare, Limits::default(), |_| panic!(
                    "inspected truncated bytes"
                ))
                .is_err());
            assert_eq!(base, page(2));
            assert!(spare.is_empty());
        }
        let mut calls = 0;
        for allowed in [false, true] {
            let result = base.refresh_checked(
                &packet,
                &mut spare,
                Limits::portable(),
                |staged: PendingRefresh<'_, Item>| {
                    calls += 1;
                    assert_eq!(staged.kind(), kind);
                    assert_eq!(staged.target(), expected);
                    assert_eq!(staged.before(), &page(2));
                    assert_eq!(staged.changes().next_back().unwrap().0, 1);
                    for (i, old, new) in staged.changes() {
                        assert_eq!(old, &page(2).rows()[i]);
                        assert_eq!(new, &next.rows()[i]);
                    }
                    if allowed {
                        Ok(())
                    } else {
                        Err(Error::SnapshotMismatch)
                    }
                },
            );
            if allowed {
                assert_eq!(result, Ok(kind));
                assert_eq!(base, next);
                let count = if let Refresh::Delta(n) = kind { n } else { 2 };
                assert_eq!(spare, &page(2).rows()[2 - count..]);
            } else {
                assert_eq!(result, Err(Error::SnapshotMismatch));
                assert_eq!(base, page(2));
                assert!(spare.is_empty());
            }
        }
        assert_eq!(calls, 2);
        assert!(base
            .refresh_checked(&packet, &mut spare, Limits::default(), |_| panic!(
                "accepted replay"
            ))
            .is_err());
        assert!(spare.is_empty());
        assert_eq!(base, next);
        base = page(2);
    }
}

#[test]
fn an_empty_update_still_requires_permission_to_advance() {
    use custom_serializer::{Delta, Error, Limits, Refresh};
    for original in [page(2), Snapshot::new(12, 2, vec![])] {
        let mut base = original.clone();
        let mut spare = page(0).into_rows();
        let packet = Delta::encode(&base, u64::MAX, base.rows()).unwrap();
        assert_eq!(
            base.refresh_checked(&packet, &mut spare, Limits::default(), |pending| {
                assert_eq!(pending.changes().len(), 0);
                assert_eq!(pending.kind(), Refresh::Delta(0));
                assert_eq!(pending.target().revision, u64::MAX);
                Err(Error::SnapshotMismatch)
            }),
            Err(Error::SnapshotMismatch)
        );
        assert_eq!(base, original);
        assert!(spare.is_empty());
        assert_eq!(
            base.refresh_checked(&packet, &mut spare, Limits::default(), |_| Ok(())),
            Ok(Refresh::Delta(0))
        );
        assert_eq!(base.revision(), u64::MAX);
        assert_eq!(base.rows(), original.rows());
    }
}

fn verify_prepared(input: &custom_serializer::PreparedSnapshot<Item>, expected: &Snapshot<Item>) {
    assert_eq!(input.state(), expected);
    let frame = expected.encode(Layout::General).unwrap();
    let message = input.message().unwrap();
    assert_eq!(message.byte_len(), frame.len());
    let mut out = vec![0; frame.len()];
    message.write_exact(&mut out).unwrap();
    assert_eq!(out, frame);
    assert_eq!(input.batch().as_bytes(), &frame[20..]);
    let order: Vec<_> = (0..expected.rows().len()).rev().collect();
    input.batch().copy_selected_into(&order, &mut out).unwrap();
    let selected: Vec<_> = order.iter().map(|i| expected.rows()[*i].clone()).collect();
    assert_eq!(out, Layout::General.encode(&selected).unwrap());
}

#[test]
fn retained_messages_follow_sparse_changes_and_full_recovery() {
    use custom_serializer::{Delta, Refresh};
    let mut current = page(2).prepare().unwrap();
    verify_prepared(&current, &page(2));
    for next in [11, 12, 67, 91, 321, 513, 911, 8215] {
        let update = Delta::encode(current.state(), next, page(next).rows()).unwrap();
        assert_eq!(current.refresh(&update), Ok(Refresh::Delta(1)));
        verify_prepared(&current, &page(next));
    }
    let zero = Delta::encode(current.state(), 8216, current.state().rows()).unwrap();
    assert_eq!(current.refresh(&zero), Ok(Refresh::Delta(0)));
    verify_prepared(&current, &Snapshot::new(12, 8216, page(8215).into_rows()));
    let mut rev = 9000;
    for layout in [
        Layout::General,
        Layout::Fixed,
        Layout::Compact,
        Layout::Columnar,
    ] {
        if layout.enabled() {
            rev += 1;
            let next = page(rev);
            let full = next.encode(layout).unwrap();
            assert_eq!(current.refresh(&full), Ok(Refresh::Full));
            verify_prepared(&current, &next);
        }
    }
    let mut final_rows = page(rev + 1).into_rows();
    final_rows[1].code.clear();
    let update = Delta::encode(current.state(), rev + 1, &final_rows).unwrap();
    assert_eq!(current.refresh(&update), Ok(Refresh::Delta(2)));
    let last = Snapshot::new(12, rev + 1, final_rows);
    verify_prepared(&current, &last);
    assert_eq!(current.into_snapshot(), last);
}

#[test]
fn retained_messages_advance_only_after_validation_and_limits() {
    use custom_serializer::{Delta, Error, Limits, Refresh};
    let mut rows = vec![page(1).rows()[0].clone(); 32];
    let base = Snapshot::new(55, 1, rows.clone());
    let bytes = base.encode(Layout::General).unwrap();
    let mut cap = Limits {
        max_frame_bytes: bytes.len() - 1,
        ..Limits::default()
    };
    assert!(matches!(
        base.clone().prepare_with_limits(cap),
        Err(Error::Limit("frame bytes"))
    ));
    cap.max_frame_bytes += 1;
    let mut current = base.clone().prepare_with_limits(cap).unwrap();
    let mut spare = page(4).into_rows();
    rows[13].code.push('!');
    let bigger = Delta::encode(&base, 2, &rows).unwrap();
    assert!(bigger.len() < bytes.len());
    let mut staged = false;
    assert_eq!(
        current.refresh_checked(&bigger, &mut spare, |p| {
            staged = true;
            assert_eq!(p.target().revision, 2);
            assert_eq!(p.changes().next().unwrap().0, 13);
            Ok(())
        }),
        Err(Error::Limit("frame bytes"))
    );
    assert!(staged && spare.is_empty());
    verify_prepared(&current, &base);
    rows[13].code.truncate(1);
    let valid = Delta::encode(&base, 2, &rows).unwrap();
    let mut bad = valid.clone();
    bad.push(0);
    assert!(current
        .refresh_checked(&bad, &mut spare, |_| panic!("malformed replacement"))
        .is_err());
    for candidate in [
        &valid,
        &Snapshot::new(55, 2, rows.clone())
            .encode(Layout::General)
            .unwrap(),
    ] {
        assert_eq!(
            current.refresh_checked(candidate, &mut spare, |proposed| {
                assert!(proposed.changes().any(|(_, old, new)| old.code != new.code));
                Err(Error::Invalid("key"))
            }),
            Err(Error::Invalid("key"))
        );
        verify_prepared(&current, &base);
        assert!(spare.is_empty());
    }
    assert_eq!(
        current.refresh_checked(&valid, &mut spare, |_| Ok(())),
        Ok(Refresh::Delta(1))
    );
    assert_eq!(spare, &base.rows()[13..14]);
    assert_eq!(
        current.refresh_checked(&valid, &mut spare, |_| panic!("stale")),
        Err(Error::SnapshotMismatch)
    );
    assert!(spare.is_empty());
    verify_prepared(&current, &Snapshot::new(55, 2, rows));
}

#[test]
fn retained_empty_and_offset_limits_are_explicit() {
    use custom_serializer::{Delta, Error, Limits, Refresh};
    let row_bytes = std::mem::size_of::<Item>();
    let mut bound = Limits {
        max_row_storage: 2 * (row_bytes + 4) - 1,
        ..Limits::default()
    };
    assert!(matches!(
        page(2).prepare_with_limits(bound),
        Err(Error::Limit("row storage"))
    ));
    bound.max_row_storage += 1;
    verify_prepared(&page(2).prepare_with_limits(bound).unwrap(), &page(2));
    let base = Snapshot::<Item>::new(28, 0, vec![]);
    bound.max_row_storage = 0;
    let mut current = base.clone().prepare_with_limits(bound).unwrap();
    let advance = Delta::encode(&base, 1, &[]).unwrap();
    assert_eq!(current.refresh(&advance), Ok(Refresh::Delta(0)));
    verify_prepared(&current, &Snapshot::new(28, 1, vec![]));
}

#[test]
fn retained_dense_update_reads_positions_within_a_small_row_budget() {
    use custom_serializer::{Delta, Limits, Refresh};
    #[derive(Record, Debug, PartialEq)]
    #[record(id = 13, version = 1)]
    struct Tiny {
        #[field(id = 1)]
        flag: bool,
    }
    let rows: Vec<_> = (0..16).map(|_| Tiny { flag: false }).collect();
    let limits = Limits {
        max_row_storage: 16 * 5,
        ..Limits::default()
    };
    let mut current = Snapshot::new(7, 2, rows)
        .prepare_with_limits(limits)
        .unwrap();
    let changed: Vec<_> = (0..16).map(|i| Tiny { flag: i != 6 }).collect();
    let delta = Delta::encode(current.state(), 3, &changed).unwrap();
    assert_eq!(current.refresh(&delta), Ok(Refresh::Delta(15)));
    assert_eq!(current.state().rows(), changed);
    assert_eq!(
        current.batch().as_bytes(),
        Layout::General.encode(&changed).unwrap()
    );
}

#[test]
fn a_failed_adapter_write_cannot_advance_the_typed_rows() {
    use custom_serializer::{Adapter, Delta, Error, Kind, Result, Value};
    struct Outbound;
    impl<'a> Adapter<'a, i64> for Outbound {
        const KIND: Kind = Kind::I64;
        const TAG: u32 = 72;
        fn as_value(n: &i64) -> Result<Value<'_>> {
            if *n < 0 {
                return Err(Error::Invalid("outbound"));
            }
            Ok(Value::I64(*n))
        }
        fn from_value(v: Value<'a>) -> Result<i64> {
            if let Value::I64(n) = v {
                Ok(n)
            } else {
                Err(Error::Invalid("source"))
            }
        }
    }
    #[derive(Record)]
    #[record(id = 12, version = 1)]
    struct Quantity {
        #[field(id=1,with=Outbound)]
        count: i64,
    }
    #[derive(Record)]
    #[record(id = 12, version = 1)]
    struct Plain {
        #[field(id = 1, tag = 72)]
        count: i64,
    }
    let mut ready = Snapshot::new(6, 1, vec![Quantity { count: 9 }, Quantity { count: 4 }])
        .prepare()
        .unwrap();
    let old = ready.batch().as_bytes().to_vec();
    let delta =
        Delta::encode_changes(ready.state().checkpoint(), 2, &[(1, Plain { count: -1 })]).unwrap();
    let full = Snapshot::new(6, 2, vec![Plain { count: 0 }, Plain { count: -1 }])
        .encode(Layout::General)
        .unwrap();
    for msg in [delta, full] {
        let mut staged = Vec::new();
        assert_eq!(
            ready.refresh_checked(&msg, &mut staged, |proposal| {
                assert_eq!(proposal.changes().last().unwrap().2.count, -1);
                Ok(())
            }),
            Err(Error::Invalid("outbound"))
        );
        assert!(staged.is_empty());
        assert_eq!(ready.state().revision(), 1);
        assert_eq!(ready.state().rows()[1].count, 4);
        assert_eq!(ready.batch().as_bytes(), old);
    }
}
