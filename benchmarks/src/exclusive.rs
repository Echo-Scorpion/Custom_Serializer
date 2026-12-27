//! Compare exclusive and immutable updates with equal storage rights.
//! Every timed call alternates complete revisions in a closed two-state cycle.
//! A transfer, query or lookup is outside this producer-only clock.
use super::{case, project, source, Batch, Parts, Study, FORMATS};
use std::hint::black_box;

impl Parts {
    fn equal_widths(&self, positions: &[usize], patch: &Self) -> bool {
        assert_eq!(positions.len() + 1, patch.ends.len());
        let mut equal = true;
        let mut next = 0;
        for (j, &i) in positions.iter().enumerate() {
            assert!(i >= next && i + 1 < self.ends.len());
            equal &= self.ends[i + 1] - self.ends[i] == patch.ends[j + 1] - patch.ends[j];
            next = i + 1;
        }
        equal
    }

    fn overwrite(&mut self, positions: &[usize], patch: &Self) {
        for (j, &i) in positions.iter().enumerate() {
            self.body[self.ends[i] as usize..self.ends[i + 1] as usize]
                .copy_from_slice(patch.bytes(j..j + 1));
        }
    }

    // This benchmark exchanges widths in pairs, so the control can use a
    // single overlapping move between each pair of changed records. Verify
    // the premise for each codec and direction inside the timed operation.
    fn swap_widths(&mut self, positions: &[usize], patch: &Self) {
        let mut pairs = positions.chunks_exact(2);
        for (k, pair) in pairs.by_ref().enumerate() {
            let (i, j) = (pair[0], pair[1]);
            let (from, stop) = (self.ends[i] as usize, self.ends[j + 1] as usize);
            let a = patch.bytes(2 * k..2 * k + 1);
            let b = patch.bytes(2 * k + 1..2 * k + 2);
            let middle = self.ends[i + 1] as usize..self.ends[j] as usize;
            let begin = from + a.len();
            assert_eq!(begin + middle.len() + b.len(), stop);
            self.body.copy_within(middle, begin);
            self.body[from..begin].copy_from_slice(a);
            self.body[stop - b.len()..stop].copy_from_slice(b);
            let prior = self.ends[i + 1];
            for end in &mut self.ends[i + 1..=j] {
                *end = begin as u32 + (*end - prior);
            }
        }
        if let &[last] = pairs.remainder() {
            self.body[self.ends[last] as usize..self.ends[last + 1] as usize]
                .copy_from_slice(patch.bytes(positions.len() - 1..positions.len()));
        }
    }

    fn duplicate(&self) -> Self {
        Self {
            body: self.body.clone(),
            ends: self.ends.clone(),
            json: self.json,
        }
    }
}

impl Batch {
    fn mutate(&mut self, positions: &[usize], patch: &Self) {
        match (self, patch) {
            (Self::Wire(batch), Self::Wire(change)) => {
                batch.replace_in_place(positions, change).unwrap()
            }
            (Self::Control(batch), Self::Control(change)) => {
                let same = batch.equal_widths(positions, change);
                if change.ends.len() == batch.ends.len() {
                    batch.body.clone_from(&change.body);
                    batch.ends.clone_from(&change.ends);
                } else if same {
                    batch.overwrite(positions, change);
                } else {
                    batch.swap_widths(positions, change);
                }
            }
            _ => unreachable!(),
        }
    }

    fn copy_edited(&self, positions: &[usize], patch: &Self) -> Self {
        if let (Self::Control(batch), Self::Control(change)) = (self, patch) {
            let same = batch.equal_widths(positions, change);
            if change.ends.len() == batch.ends.len() {
                return Self::Control(change.duplicate());
            }
            if same && positions.len() <= (batch.ends.len() - 1) / 4 {
                let mut next = batch.duplicate();
                next.overwrite(positions, change);
                return Self::Control(next);
            }
        }
        self.replaced(positions, patch)
    }
}

pub(super) fn exercise(study: &Study, n: usize) {
    let input = source(n);
    let sorted = (0..n).collect::<Vec<_>>();
    for (fraction, step) in [("sparse", 100), ("tenth", 10), ("all", 1)] {
        if n == 1 && step != 1 {
            continue;
        }
        let selection = (0..n).step_by(step).collect::<Vec<_>>();
        for shape in ["same", "shift"] {
            if shape == "shift" && n == 1 {
                continue;
            }
            let positions = selection.as_slice();
            let mut a = project(&input);
            let mut b = a.clone();
            for &i in positions {
                // 0.0 and 1.0 occupy the same number of bytes in all four codecs.
                b[i].secondary = 1.0;
            }
            if shape == "shift" {
                // Exchange description widths while keeping identifiers and
                // total frame size unchanged. An unpaired row changes quantity only.
                for pair in positions.chunks_exact(2) {
                    let (i, j) = (pair[0], pair[1]);
                    a[i].description = "Nut";
                    a[j].description = "Socket Ø 8 mm";
                    b[i].description = a[j].description;
                    b[j].description = a[i].description;
                }
            }
            let partial = [&a, &b].map(|rows| {
                positions
                    .iter()
                    .map(|&i| rows[i].clone())
                    .collect::<Vec<_>>()
            });
            let patches = &partial;
            let mut copy = Vec::new();
            let mut mutate = Vec::new();
            let mut staged = Vec::new();
            let mut apply = Vec::new();
            for fmt in FORMATS {
                let expected = [fmt.encode(&a), fmt.encode(&b)];
                let bytes = expected[0].len();
                assert_eq!(expected[1].len(), bytes);
                assert_ne!(expected[0], expected[1]);
                let previous = [fmt.prepare(&a), fmt.prepare(&b)];
                let ready = [fmt.prepare(&patches[0]), fmt.prepare(&patches[1])];
                let mut batch = fmt.prepare(&a);
                let mut out = Vec::new();
                for next in [1, 0] {
                    batch.mutate(positions, &ready[next]);
                    batch.select(&sorted, &mut out);
                    assert_eq!(out, expected[next]);
                    let snapshot = previous[1 - next].copy_edited(positions, &ready[next]);
                    snapshot.select(&sorted, &mut out);
                    assert_eq!(out, expected[next]);
                    previous[1 - next].select(&sorted, &mut out);
                    assert_eq!(out, expected[1 - next]);
                }
                let name = fmt.name();
                let mut next = 0;
                copy.push(case(name, bytes, move || {
                    next = 1 - next;
                    previous[1 - next].copy_edited(
                        black_box(positions),
                        &fmt.prepare(black_box(&patches[next])),
                    )
                }));
                let mut next = 0;
                mutate.push(case(name, bytes, move || {
                    next = 1 - next;
                    batch.mutate(
                        black_box(positions),
                        &fmt.prepare(black_box(&patches[next])),
                    );
                    black_box(&batch);
                }));
                let previous = [fmt.prepare(&a), fmt.prepare(&b)];
                let mut next = 0;
                staged.push(case(name, bytes, move || {
                    next = 1 - next;
                    previous[1 - next].copy_edited(black_box(positions), black_box(&ready[next]))
                }));
                let ready = [fmt.prepare(&patches[0]), fmt.prepare(&patches[1])];
                let mut batch = fmt.prepare(&a);
                let mut next = 0;
                apply.push(case(name, bytes, move || {
                    next = 1 - next;
                    batch.mutate(black_box(positions), black_box(&ready[next]));
                    black_box(&batch);
                }));
            }
            for (method, cases) in [
                ("copy", copy),
                ("mutate", mutate),
                ("staged", staged),
                ("apply", apply),
            ] {
                study.time(
                    n,
                    "exclusive",
                    &format!("{method}_{fraction}_{shape}"),
                    cases,
                );
            }
        }
    }
}

#[test]
fn alternating_replacements_keep_the_entire_previous_and_new_values() {
    for n in [1, 200, 500] {
        exercise(&Study::new(true, false), n);
    }
}
