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
