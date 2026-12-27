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
