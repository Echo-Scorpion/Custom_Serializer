#![cfg(feature = "derive")]

use custom_serializer::{Error, General, Layout, Limits, Presence, Record};

#[derive(Clone, Debug, PartialEq, Record)]
#[record(id = 621, version = 2)]
struct Entry<'a> {
    #[field(id = 1, max_len = 80)]
    code: &'a str,
    #[field(id = 2, max_len = 48)]
    note: Presence<&'a [u8]>,
    #[field(id = 3)]
    value: Option<f64>,
    #[field(id = 4)]
    active: bool,
}

fn rows(n: usize) -> Vec<Entry<'static>> {
    (0..n)
        .map(|i| Entry {
            code: [
                "",
                "B",
                "橡圈",
                "line\n\0\u{feff}",
                "C-901 box of replacement seals",
            ][i % 5],
            note: match i % 4 {
                0 => Presence::Missing,
                1 => Presence::Null,
                2 => Presence::Value(b""),
                _ => Presence::Value(&[255, 0, 8]),
            },
            value: [Some(-0.0), Some(f64::MAX), None][i % 3],
            active: i % 2 == 0,
        })
        .collect()
}

#[cfg(panic = "unwind")]
#[test]
fn interrupted_projections_do_not_leave_stale_or_partial_output() {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let mut out = vec![0x55; 16384];
    let before = out.capacity();
    for boundary in [0, 31, 32, 33, 128] {
        let source = rows(129);
        let interrupted = catch_unwind(AssertUnwindSafe(|| {
            let iter = source.iter().enumerate().map(|(i, r)| {
                assert_ne!(i, boundary);
                r.clone()
            });
            General::encode_iter_into(iter, &mut out).unwrap();
        }));
        assert!(interrupted.is_err());
        assert!(
            out.is_empty(),
            "interrupted iterator at {boundary} left {} bytes",
            out.len()
        );
        assert!(out.capacity() >= before);
        General::encode_into(&source, &mut out).unwrap();
        assert_eq!(out, General::encode(&source).unwrap());
        #[cfg(feature = "bindings")]
        {
            let template = custom_serializer::Template::from_bytes(
                &General::encode::<Entry<'_>>(&[]).unwrap(),
            )
            .unwrap();
            let interrupted = catch_unwind(AssertUnwindSafe(|| {
                template
                    .try_encode_into::<Error>(source.len(), &mut out, Limits::portable(), |i, w| {
                        w.push(source[i].field(0)?)?;
                        assert_ne!(i, boundary);
                        for field in 1..4 {
                            w.push(source[i].field(field)?)?;
                        }
                        Ok(())
                    })
                    .unwrap();
            }));
            assert!(interrupted.is_err());
            assert!(out.is_empty());
        }
    }
}

#[test]
fn every_layout_replaces_poisoned_storage_and_respects_a_smaller_limit() {
    let mut out = vec![0x7f; 65536];
    let mut value = 0u8;
    for n in [130, 0, 3, 64, 33, 1, 129] {
        let data = rows(n);
        for layout in [
            Layout::General,
            #[cfg(feature = "compact")]
            Layout::Compact,
            #[cfg(feature = "fixed")]
            Layout::Fixed,
            #[cfg(feature = "columnar")]
            Layout::Columnar,
        ] {
            let expected = layout.encode(&data).unwrap();
            let original = out.capacity();
            let mut limits = Limits {
                max_frame_bytes: expected.len(),
                ..Limits::portable()
            };
            for keep in [0, 1, 23, expected.len() / 2, expected.len(), original] {
                out.resize(keep, 0);
                out.fill(value.wrapping_add(1));
                value = value.wrapping_add(13);
                layout.encode_into(&data, &mut out, limits).unwrap();
                assert_eq!(out, expected);
                assert_eq!(out.capacity(), original);
            }
            out.resize(original, 0xff);
            limits.max_frame_bytes -= 1;
            assert_eq!(
                layout.encode_into(&data, &mut out, limits),
                Err(Error::Limit("frame bytes"))
            );
            assert!(out.is_empty());
        }
    }
}

#[cfg(feature = "delta")]
#[test]
fn frames_and_revision_envelopes_can_share_one_initialized_buffer() {
    use custom_serializer::{Delta, Snapshot};
    let mut out = vec![0x93; 65536];
    for n in [180, 1, 99, 0, 32, 33, 77] {
        let data = rows(n);
        let snapshot = Snapshot::new(193, 5, data.clone());
        let base = snapshot.checkpoint();
        let want = snapshot.encode(Layout::General).unwrap();
        let limits = Limits {
            max_frame_bytes: want.len(),
            ..Limits::portable()
        };
        snapshot
            .encode_into(Layout::General, &mut out, limits)
            .unwrap();
        assert_eq!(out, want);
        let changes = data
            .iter()
            .cloned()
            .enumerate()
            .step_by(2)
            .collect::<Vec<_>>();
        let delta = Delta::encode_changes(base, 6, &changes).unwrap();
        let exact = Limits {
            max_frame_bytes: delta.len(),
            ..limits
        };
        Delta::encode_changes_into(base, 6, &changes, &mut out, exact).unwrap();
        assert_eq!(out, delta);
        let frame = General::encode(&data).unwrap();
        General::encode_iter_into(data.iter().cloned(), &mut out).unwrap();
        assert_eq!(out, frame);

        #[cfg(feature = "bindings")]
        {
            use custom_serializer::{Cells, Template};
            let template =
                Template::from_bytes(&General::encode::<Entry<'_>>(&[]).unwrap()).unwrap();
            let push = |i: usize, w: &mut Cells<'_, '_>| -> Result<(), Error> {
                for j in 0..4 {
                    w.push(data[i].field(j)?)?;
                }
                Ok(())
            };
            out.resize(65536, 0x9a);
            template
                .try_encode_snapshot_into(base, &mut out, limits, push)
                .unwrap();
            assert_eq!(out, want);
            template
                .try_encode_changes_into::<Error>(
                    base,
                    6,
                    changes.len(),
                    &mut out,
                    exact,
                    |i, w| {
                        let at = changes[i].0;
                        push(at, w)?;
                        Ok(at)
                    },
                )
                .unwrap();
            assert_eq!(out, delta);
            template.try_encode_into(n, &mut out, limits, push).unwrap();
            assert_eq!(out, frame);
        }
        assert_eq!(
            Delta::encode_changes_into(base, 5, &changes, &mut out, exact),
            Err(Error::SnapshotMismatch)
        );
        assert!(out.is_empty());
    }
}
