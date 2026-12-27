#![cfg(all(feature = "derive", feature = "delta"))]
use custom_serializer::{Delta, Record, Snapshot};

#[derive(Clone, Record, Debug, PartialEq)]
#[record(id = 273, version = 5)]
struct State {
    #[field(id = 1)]
    label: String,
    #[field(id = 2)]
    total: f64,
}
fn rows() -> Vec<State> {
    (0..20)
        .map(|i| State {
            label: format!("P{i:05}"),
            total: 0.0,
        })
        .collect()
}

#[test]
fn apply_is_atomic_and_checks_stream_revision_and_positions() {
    let mut snap = Snapshot::new(101, 6, rows());
    let mut new = rows();
    new[2].label = "changed".into();
    new[15].total = -0.0;
    let patch = Delta::encode(&snap, 8, &new).unwrap();
    assert_eq!(
        patch,
        Delta::encode_known(&snap, 8, &new, &[2, 15]).unwrap()
    );
    assert!(patch.len() < custom_serializer::General::encode(&new).unwrap().len());
    for n in 0..patch.len() {
        assert!(snap.apply(&patch[..n]).is_err());
        assert_eq!(snap.revision(), 6);
        assert_eq!(snap.rows(), rows());
    }
    for offset in [4, 12, 28, 36, 40] {
        let mut corrupt = patch.clone();
        corrupt[offset..offset + 4].fill(255);
        assert!(snap.apply(&corrupt).is_err());
    }
    let mut duplicate = patch.clone();
    duplicate[40..44].copy_from_slice(&2u32.to_le_bytes());
    assert!(snap.apply(&duplicate).is_err());
    assert!(Delta::encode_known(&snap, 8, &new, &[15, 2]).is_err());
    assert!(Delta::encode_known(&snap, 8, &new, &[20]).is_err());
    assert!(Delta::encode(&snap, 6, &new).is_err());
    assert!(Delta::encode(&snap, 8, &new[..10]).is_err());
    assert_eq!(snap.rows(), rows());
    assert_eq!(snap.apply(&patch).unwrap(), 2);
    assert_eq!(snap.rows(), new);
    assert!(snap.rows()[15].total.is_sign_negative());
    assert_eq!(snap.revision(), 8);
    assert!(snap.apply(&patch).is_err());
    let none = Delta::encode(&snap, 9, &new).unwrap();
    assert_eq!(snap.apply(&none).unwrap(), 0);
    assert_eq!(snap.revision(), 9);
}

#[test]
fn consecutive_patches_reuse_displaced_rows_after_validation() {
    let mut page = Snapshot::new(12, 1, rows());
    let previous = page.rows()[6].label.as_ptr();
    let mut next = rows();
    next[6].label = "new-06".into();
    next[11].total = 42.0;
    let first = Delta::encode(&page, 2, &next).unwrap();
    let mut spare = Vec::new();
    assert_eq!(page.apply_reusing(&first, &mut spare), Ok(2));
    assert_eq!(page.rows(), next);
    assert_eq!(page.revision(), 2);
    assert_eq!(spare, [rows()[6].clone(), rows()[11].clone()]);

    next[2].label = "next02".into();
    let second = Delta::encode(&page, 3, &next).unwrap();
    assert_eq!(page.apply_reusing(&second, &mut spare), Ok(1));
    assert_eq!(page.rows(), next);
    assert_eq!(page.rows()[2].label.as_ptr(), previous);
    assert_eq!(spare, [rows()[2].clone()]);

    let empty = Delta::encode(&page, 4, &next).unwrap();
    assert_eq!(page.apply_reusing(&empty, &mut spare), Ok(0));
    assert_eq!(page.revision(), 4);
    assert!(spare.is_empty());
}

#[test]
fn staging_errors_clear_spare_rows_without_touching_the_page() {
    use custom_serializer::{Error, Limits};
    let mut page = Snapshot::new(82, 10, rows());
    let mut next = rows();
    next[1].label = "first".into();
    next[17].total = 17.0;
    let patch = Delta::encode(&page, 11, &next).unwrap();
    let mut spare = next.clone();
    let mut broken = patch.clone();
    // The final value is an f64. The first replacement is already staged
    // by the time this invalid number is encountered.
    let tail = broken.len() - 8;
    broken[tail..].copy_from_slice(&f64::NAN.to_le_bytes());
    assert_eq!(
        page.apply_reusing(&broken, &mut spare),
        Err(Error::Invalid("non-finite number"))
    );
    assert!(spare.is_empty());
    assert_eq!(page.rows(), rows());
    assert_eq!(page.revision(), 10);

    spare = rows();
    let limits = Limits {
        max_row_storage: std::mem::size_of::<State>(),
        ..Limits::default()
    };
    assert_eq!(
        page.apply_reusing_with_limits(&patch, &mut spare, limits),
        Err(Error::Limit("row storage"))
    );
    assert!(spare.is_empty());
    assert_eq!(page.rows(), rows());
    assert_eq!(page.revision(), 10);
    assert_eq!(page.apply_reusing(&patch, &mut spare), Ok(2));
    assert_eq!(
        page.apply_reusing(&patch, &mut spare),
        Err(Error::SnapshotMismatch)
    );
    assert!(spare.is_empty());
    assert_eq!(page.rows(), next);
    assert_eq!(page.revision(), 11);
}

#[test]
fn wire_comparison_observes_signed_zero_presence_and_invalid_numbers() {
    #[derive(Record)]
    #[record(id = 897, version = 1)]
    struct Counter<'a> {
        #[field(id = 1)]
        counter: Option<f32>,
        #[field(id = 2)]
        label: custom_serializer::Presence<&'a str>,
    }
    use custom_serializer::Presence::{Missing, Null, Value};
    let a = Counter {
        counter: Some(0.0),
        label: Missing,
    };
    let positive = Counter {
        counter: Some(0.0),
        label: Missing,
    };
    let negative = Counter {
        counter: Some(-0.0),
        label: Missing,
    };
    let invalid = Counter {
        counter: Some(f32::INFINITY),
        label: Missing,
    };
    assert!(a.wire_eq(&positive).unwrap());
    assert!(!a.wire_eq(&negative).unwrap());
    assert!(!invalid.wire_eq(&invalid).unwrap());
    for label in [Null, Value("")] {
        assert!(!a
            .wire_eq(&Counter {
                counter: Some(0.0),
                label
            })
            .unwrap());
    }
    let base = Snapshot::new(12, 65, vec![a]);
    assert!(Delta::encode(&base, 66, &[invalid]).is_err());
    assert_eq!(
        Delta::encode(&base, 66, std::slice::from_ref(&negative)).unwrap(),
        Delta::encode_known(&base, 66, &[negative], &[0]).unwrap(),
    );
}

#[test]
fn the_delta_limit_includes_positions_metadata_and_long_replacements() {
    use custom_serializer::{Error, Limits};
    let base = Snapshot::new(44, 1, rows());
    let mut replacement = rows();
    for (i, value) in replacement.iter_mut().enumerate() {
        value.label = if i == 3 {
            "ø".repeat(2048)
        } else {
            String::new()
        };
    }
    for count in [0, 1, 3, replacement.len()] {
        let mut next = rows();
        next[..count].clone_from_slice(&replacement[..count]);
        let indices: Vec<_> = (0..count).collect();
        let expected = Delta::encode(&base, 2, &next).unwrap();
        let encode = |max_frame_bytes| {
            let limits = Limits {
                max_frame_bytes,
                ..Limits::default()
            };
            Delta::encode_with_limits(&base, 2, &next, Some(&indices), limits)
        };
        assert_eq!(encode(expected.len() - 1), Err(Error::Limit("frame bytes")));
        assert_eq!(encode(expected.len()).unwrap(), expected);
        let mut page = base.clone();
        assert_eq!(page.apply(&expected).unwrap(), count);
        assert_eq!(page.rows(), next);
    }
}

#[test]
fn sparse_updates_stop_at_the_callers_budget_and_never_mask_a_bad_base() {
    use custom_serializer::{Error, Limits};
    let base = Snapshot::new(77, 2, rows());
    let mut proposed = rows();
    let unchanged = Delta::encode_if_sparse(&base, 3, &proposed, 0)
        .unwrap()
        .unwrap();
    assert_eq!(
        unchanged,
        Delta::encode_known(&base, 3, &proposed, &[]).unwrap()
    );

    proposed[0].total = -0.0;
    assert!(Delta::encode_if_sparse(&base, 3, &proposed, 0)
        .unwrap()
        .is_none());
    let exact = Delta::encode_if_sparse(&base, 3, &proposed, 1)
        .unwrap()
        .unwrap();
    assert_eq!(exact, Delta::encode(&base, 3, &proposed).unwrap());

    proposed[1].total = 42.5;
    assert!(Delta::encode_if_sparse(&base, 3, &proposed, 1)
        .unwrap()
        .is_none());
    assert_eq!(
        Delta::encode_if_sparse(&base, 2, &proposed, 0),
        Err(Error::SnapshotMismatch)
    );
    assert_eq!(
        Delta::encode_if_sparse(&base, 3, &proposed[..2], 0),
        Err(Error::SnapshotMismatch)
    );
    assert!(Delta::encode_if_sparse_with_limits(
        &base,
        3,
        &proposed,
        Some(&[2, 1]),
        0,
        Limits::default()
    )
    .is_err());
    assert!(Delta::encode_if_sparse_with_limits(
        &base,
        3,
        &proposed,
        Some(&[0, 1]),
        1,
        Limits::default()
    )
    .unwrap()
    .is_none());
    assert!(Delta::encode_if_sparse_with_limits(
        &base,
        3,
        &proposed,
        None,
        1,
        Limits {
            max_rows: 4,
            ..Limits::default()
        }
    )
    .is_err());
    assert_eq!(base.revision(), 2);
    assert_eq!(base.rows(), rows());
}

#[test]
fn checkpoint_and_replacements_suffice_without_materializing_a_new_page() {
    use custom_serializer::{Checkpoint, Limits};
    let mut page = Snapshot::new(7, 3, rows());
    let mut next = rows();
    next[0].label = "β".to_string();
    next[3].total = -0.0;
    let changed = [(0usize, next[0].clone()), (3, next[3].clone())];
    let checkpoint = Checkpoint {
        stream: 7,
        revision: 3,
        count: 20,
    };
    assert_eq!(page.checkpoint(), checkpoint);
    let expected = Delta::encode(&page, 4, &next).unwrap();
    let mut buf = Vec::with_capacity(512);
    let allocation = buf.as_ptr();
    Delta::encode_changes_into(checkpoint, 4, &changed, &mut buf, Limits::default()).unwrap();
    assert_eq!(buf.as_ptr(), allocation);
    assert_eq!(buf, expected);
    assert_eq!(
        Delta::encode_changes(checkpoint, 4, &changed).unwrap(),
        expected
    );
    assert_eq!(page.apply(&buf), Ok(2));
    assert_eq!(page.rows(), next);
    assert!(page.rows()[3].total.is_sign_negative());
}

#[test]
fn invalid_replacements_and_limit_errors_clear_any_previous_message() {
    use custom_serializer::Limits;
    let base = Snapshot::new(7, 3, rows()).checkpoint();
    let first = rows().remove(0);
    let invalid = State {
        label: "invalid".into(),
        total: f64::NAN,
    };
    let mut out = vec![99];
    for (revision, changes) in [
        (3, vec![]),
        (4, vec![(20, first.clone())]),
        (4, vec![(1, first.clone()), (1, first.clone())]),
        (4, vec![(4, first.clone()), (1, first.clone())]),
        (4, vec![(0, first.clone()), (1, invalid)]),
    ] {
        out.push(1);
        assert!(
            Delta::encode_changes_into(base, revision, &changes, &mut out, Limits::default())
                .is_err()
        );
        assert!(out.is_empty());
    }
    let changes = [(0, first)];
    let good = Delta::encode_changes(base, 4, &changes).unwrap();
    for limits in [
        Limits {
            max_rows: 1,
            ..Limits::default()
        },
        Limits {
            max_frame_bytes: good.len() - 1,
            ..Limits::default()
        },
    ] {
        out.extend_from_slice(&good);
        assert!(Delta::encode_changes_into(base, 4, &changes, &mut out, limits).is_err());
        assert!(out.is_empty());
    }
}
