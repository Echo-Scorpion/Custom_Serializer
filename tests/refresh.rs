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
