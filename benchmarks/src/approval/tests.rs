use super::*;
use custom_serializer::BoundedText;

#[test]
fn ordered_stock_preserves_wide_revisions_and_all_eight_totals() {
    let fixture = Fixture::new(4, 4);
    assert_eq!(
        fixture.grant(BASE).totals,
        [1270, 88, 46, 480006, 3, 2, 2, 1]
    );
    assert_eq!(
        fixture.grant(BASE + 1).totals,
        [1298, 88, 46, 482806, 3, 2, 1, 2]
    );
    for codec in CODECS {
        for policy in [Policy::Scan, Policy::Adjust] {
            let mut client = fixture.load(codec);
            let mut out = buffer();
            for revision in BASE + 1..=BASE + 4 {
                let (grant, changes) = fixture.step(revision);
                let packet = codec.write(client.checkpoint(), revision, changes, &mut out);
                client.apply(packet, grant, ACTIVE, policy).unwrap();
                fixture.check(&client, revision);
                assert!(client.apply(packet, grant, ACTIVE, policy).is_err());
                fixture.check(&client, revision);
            }
        }
    }
}

#[test]
fn load_checks_the_live_context_keys_revision_and_totals() {
    let fixture = Fixture::new(16, 0);
    let expected = fixture.initial.rows();
    for codec in CODECS {
        let seed = codec.seed(&fixture.initial);
        let grant = fixture.grant(BASE);
        let load = |bytes: &[u8], keys: &[Stock], grant, live| {
            Client::load(codec, bytes, keys, grant, live)
        };
        let mut reordered = expected.to_vec();
        reordered.swap(3, 4);
        assert!(load(&seed, &reordered, grant, ACTIVE).is_err());
        assert!(load(&seed, &expected[..15], grant, ACTIVE).is_err());
        assert!(load(&seed, expected, fixture.grant(BASE + 1), ACTIVE).is_err());
        assert!(load(
            &seed,
            expected,
            grant,
            Scope {
                day: ACTIVE.day + 1,
                ..ACTIVE
            }
        )
        .is_err());
        let mut wrong = grant;
        wrong.totals[2] += 1;
        assert!(load(&seed, expected, wrong, ACTIVE).is_err());
        assert!(load(&seed[..seed.len() - 1], expected, grant, ACTIVE).is_err());
        let mut extra = seed.clone();
        extra.push(0);
        assert!(load(&extra, expected, grant, ACTIVE).is_err());
        fixture.check(&load(&seed, expected, grant, ACTIVE).unwrap(), BASE);
    }
}

#[test]
fn rejected_changes_never_advance_or_poison_a_retry() {
    for edits in [0, 1, 4, 8, 16] {
        let fixture = Fixture::new(16, edits);
        let (grant, changes) = fixture.step(BASE + 1);
        let base = fixture.initial.checkpoint();
        for codec in CODECS {
            let mut out = buffer();
            let packet = codec.write(base, BASE + 1, changes, &mut out).to_vec();
            for policy in [Policy::Scan, Policy::Adjust] {
                let mut client = fixture.load(codec);
                let mut reject = |bytes: &[u8], proposed, live| {
                    assert!(client.apply(bytes, proposed, live, policy).is_err());
                    fixture.check(&client, BASE);
                };
                for live in [
                    Scope {
                        role: ACTIVE.role + 1,
                        ..ACTIVE
                    },
                    Scope {
                        actor: ACTIVE.actor + 1,
                        ..ACTIVE
                    },
                    Scope {
                        generation: ACTIVE.generation + 1,
                        ..ACTIVE
                    },
                    Scope {
                        day: ACTIVE.day + 1,
                        ..ACTIVE
                    },
                ] {
                    reject(&packet, grant, live);
                    reject(
                        &packet,
                        Grant {
                            scope: live,
                            ..grant
                        },
                        live,
                    );
                }
                for i in 0..8 {
                    let mut wrong = grant;
                    wrong.totals[i] += 1;
                    reject(&packet, wrong, ACTIVE);
                }
                reject(&packet, fixture.grant(BASE + 2), ACTIVE);
                for mismatch in [
                    Checkpoint {
                        stream: base.stream + 1,
                        ..base
                    },
                    Checkpoint {
                        revision: base.revision - 1,
                        ..base
                    },
                    Checkpoint {
                        count: base.count + 1,
                        ..base
                    },
                ] {
                    reject(
                        codec.write(mismatch, BASE + 1, changes, &mut out),
                        grant,
                        ACTIVE,
                    );
                }
                if !changes.is_empty() {
                    let mut wrong = changes.to_vec();
                    wrong.last_mut().unwrap().1.key = BoundedText::new("OTHER").unwrap();
                    reject(codec.write(base, BASE + 1, &wrong, &mut out), grant, ACTIVE);
                }
                for length in 0..packet.len() {
                    reject(&packet[..length], grant, ACTIVE);
                }
                let mut extra = packet.clone();
                extra.push(0);
                reject(&extra, grant, ACTIVE);
                reject(&vec![0; MAX_BYTES + 1], grant, ACTIVE);
                client.apply(&packet, grant, ACTIVE, policy).unwrap();
                fixture.check(&client, BASE + 1);
            }
        }
    }
}

#[test]
fn serde_controls_reject_ambiguous_positions_before_indexing_rows() {
    let fixture = Fixture::new(4, 4);
    let (grant, changes) = fixture.step(BASE + 1);
    let base = fixture.initial.checkpoint();
    for codec in [Codec::Serde(Control::Json), Codec::Serde(Control::Postcard)] {
        let mut out = buffer();
        let mut client = fixture.load(codec);
        let mut reversed = changes.to_vec();
        reversed.reverse();
        let mut duplicate = changes.to_vec();
        duplicate[1] = duplicate[0];
        let mut outside = changes.to_vec();
        outside[3].0 = base.count;
        for invalid in [reversed, duplicate, outside, vec![changes[0]; 5]] {
            let packet = codec.write(base, BASE + 1, &invalid, &mut out);
            assert!(client.apply(packet, grant, ACTIVE, Policy::Adjust).is_err());
            fixture.check(&client, BASE);
        }
        let valid = codec.write(base, BASE + 1, changes, &mut out);
        client.apply(valid, grant, ACTIVE, Policy::Adjust).unwrap();
        fixture.check(&client, BASE + 1);
    }
}

#[test]
fn a_newer_snapshot_or_a_revision_gap_cannot_impersonate_an_empty_delta() {
    let fixture = Fixture::new(16, 0);
    let base = fixture.initial.checkpoint();
    let newer = Snapshot::new(base.stream, BASE + 1, fixture.initial.rows().to_vec());
    for codec in CODECS {
        let mut client = fixture.load(codec);
        let mut out = buffer();
        let skipped = codec.write(base, BASE + 2, &[], &mut out);
        for policy in [Policy::Scan, Policy::Adjust] {
            assert!(client
                .apply(skipped, fixture.grant(BASE + 2), ACTIVE, policy)
                .is_err());
            assert!(client
                .apply(&codec.seed(&newer), fixture.grant(BASE + 1), ACTIVE, policy)
                .is_err());
            fixture.check(&client, BASE);
        }
    }
}

#[test]
fn small_study_checks_the_timed_state_for_every_route() {
    let study = Study::new(true, false);
    for n in [1, 16] {
        exercise(&study, n);
    }
}
