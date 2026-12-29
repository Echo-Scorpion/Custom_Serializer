//! Match typed, known changes on all routes. The writer alternates two complete
//! sets of values while every revision advances, including empty deltas.
mod client;
mod controls;
mod stock;
#[cfg(test)]
mod tests;

use crate::shared::{case, Study};
use client::{Client, Codec};
use controls::Control;
use custom_serializer::{Checkpoint, Delta, Snapshot};
use std::hint::black_box;
use stock::{totals, Grant, Policy, Scope, Stock, Totals};

type Change = (usize, Stock);
const BASE: u64 = 1 << 53;
const ACTIVE: Scope = Scope {
    actor: 19,
    role: 3,
    generation: 91,
    day: 21_301,
};
const MAX_BYTES: usize = 512 * 1024;
const CODECS: [Codec; 3] = [
    Codec::Serde(Control::Json),
    Codec::Serde(Control::Postcard),
    Codec::General,
];

fn buffer() -> Vec<u8> {
    vec![0; MAX_BYTES]
}

struct Fixture {
    initial: Snapshot<Stock>,
    revised: Vec<Stock>,
    changes: [Vec<Change>; 2],
    sums: [Totals; 2],
}

impl Fixture {
    fn new(n: usize, k: usize) -> Self {
        let rows: Vec<_> = (0..n).map(|i| Stock::example(i, false)).collect();
        let mut revised = rows.clone();
        let mut changes = [Vec::new(), Vec::new()];
        for j in 0..k {
            let i = (2 * j + 1) * n / (2 * k);
            revised[i] = Stock::example(i, true);
            changes[0].push((i, rows[i]));
            changes[1].push((i, revised[i]));
        }
        let sums = [totals(&rows), totals(&revised)];
        Self {
            initial: Snapshot::new((1 << 61) + 175, BASE, rows),
            revised,
            changes,
            sums,
        }
    }

    fn grant(&self, revision: u64) -> Grant {
        Grant {
            target: Checkpoint {
                revision,
                ..self.initial.checkpoint()
            },
            scope: ACTIVE,
            totals: self.sums[(revision & 1) as usize],
        }
    }

    fn step(&self, revision: u64) -> (Grant, &[Change]) {
        (self.grant(revision), &self.changes[(revision & 1) as usize])
    }

    fn load(&self, codec: Codec) -> Client {
        let seed = codec.seed(&self.initial);
        let client =
            Client::load(codec, &seed, self.initial.rows(), self.grant(BASE), ACTIVE).unwrap();
        self.check(&client, BASE);
        client
    }

    fn rows(&self, revision: u64) -> &[Stock] {
        if revision & 1 == 0 {
            self.initial.rows()
        } else {
            &self.revised
        }
    }

    // Discover the edits from whole pages and use ordinary allocating writers.
    // This reference never reads the prepared changes or uses the timed buffer.
    fn reference(&self, codec: Codec, revision: u64) -> Vec<u8> {
        let old = self.rows(revision - 1);
        let new = self.rows(revision);
        let stream = self.initial.stream();
        if let Codec::Serde(control) = codec {
            let header = (stream, revision - 1, revision, old.len());
            let edits: Vec<_> = old
                .iter()
                .zip(new)
                .enumerate()
                .filter_map(|(i, (a, b))| (a != b).then_some((i, b)))
                .collect();
            let packet = (header, edits);
            match control {
                Control::Json => serde_json::to_vec(&packet).unwrap(),
                Control::Postcard => postcard::to_allocvec(&packet).unwrap(),
            }
        } else {
            let base = Snapshot::new(stream, revision - 1, old.to_vec());
            Delta::encode(&base, revision, new).unwrap()
        }
    }

    fn check(&self, client: &Client, revision: u64) {
        let expected = self.rows(revision);
        assert_eq!(client.rows(), expected);
        assert_eq!(client.checkpoint(), self.grant(revision).target);
        assert_eq!(client.approved.target, client.checkpoint());
        assert_eq!(client.approved.scope, ACTIVE);
        assert_eq!(client.approved.totals, totals(expected));
    }
}

struct Run {
    codec: Codec,
    client: Client,
    base: Checkpoint,
    out: Vec<u8>,
    bytes: usize,
}

impl Run {
    fn new(codec: Codec, fixture: &Fixture, policy: Option<Policy>) -> Self {
        let mut run = Self {
            codec,
            client: fixture.load(codec),
            base: fixture.initial.checkpoint(),
            out: buffer(),
            bytes: 0,
        };
        // Check both directions before timing, also for write-only cases.
        let verify = Some(policy.unwrap_or(Policy::Adjust));
        run.advance(fixture, verify);
        run.verify(fixture, verify);
        let length = run.bytes;
        run.advance(fixture, verify);
        run.verify(fixture, verify);
        assert_eq!(length, run.bytes);
        run
    }

    fn advance(&mut self, fixture: &Fixture, policy: Option<Policy>) {
        let next = self.base.revision + 1;
        let (grant, edits) = fixture.step(next);
        let packet = self
            .codec
            .write(black_box(self.base), next, black_box(edits), &mut self.out);
        self.bytes = black_box(packet).len();
        if let Some(check) = policy {
            self.client
                .apply(
                    black_box(packet),
                    black_box(grant),
                    black_box(ACTIVE),
                    check,
                )
                .unwrap();
            black_box(&self.client);
        }
        self.base.revision = next;
    }

    fn verify(&self, fixture: &Fixture, policy: Option<Policy>) {
        let revision = self.base.revision;
        let bytes = fixture.reference(self.codec, revision);
        assert_eq!(bytes, &self.out[..self.bytes]);
        if policy.is_some() {
            fixture.check(&self.client, revision);
        }
    }
}

pub(super) fn exercise(study: &Study, n: usize) {
    let seed = Fixture::new(n, 0);
    let loads = CODECS.into_iter().map(|codec| {
        let bytes = codec.seed(&seed.initial);
        let rows = seed.initial.rows();
        let grant = seed.grant(BASE);
        let opened = Client::load(codec, &bytes, rows, grant, ACTIVE).unwrap();
        seed.check(&opened, BASE);
        case(codec.name(), bytes.len(), move || {
            Client::load(
                codec,
                black_box(&bytes),
                black_box(rows),
                black_box(grant),
                black_box(ACTIVE),
            )
            .unwrap()
        })
    });
    study.time(n, "approval", "load", loads.collect());

    let mut counts = vec![0, 1, n.min(4), n / 2, n];
    counts.sort_unstable();
    counts.dedup();
    for k in counts {
        let fixture = Fixture::new(n, k);
        for (stage, policy) in [
            ("write", None),
            ("scan", Some(Policy::Scan)),
            ("adjust", Some(Policy::Adjust)),
        ] {
            let mut runs = CODECS.map(|codec| Run::new(codec, &fixture, policy));
            let cases = runs.iter_mut().map(|run| {
                case(run.codec.name(), run.bytes, || {
                    run.advance(&fixture, policy)
                })
            });
            study.time(n, "approval", &format!("{stage}_{k}"), cases.collect());
            for run in runs {
                run.verify(&fixture, policy);
            }
        }
    }
}
