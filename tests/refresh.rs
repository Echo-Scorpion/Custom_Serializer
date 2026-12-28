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
