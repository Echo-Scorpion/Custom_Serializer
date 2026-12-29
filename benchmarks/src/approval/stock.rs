//! The consumer checks an independent grant before changing its visible page.
use custom_serializer::{BoundedText, Checkpoint, Error, Presence, Record, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Record, Serialize, Deserialize)]
#[record(id = 81, version = 1)]
#[serde(from = "Fields", into = "Fields")]
pub(super) struct Stock {
    #[field(id = 1, max_len = 16)]
    pub key: BoundedText<16>,
    #[field(id = 2)]
    on_hand: i64,
    #[field(id = 3)]
    allocated: i64,
    #[field(id = 4)]
    incoming: i64,
    #[field(id = 5)]
    cents: i64,
    #[field(id = 6)]
    active: bool,
    #[field(id = 7)]
    count_day: Option<u32>,
    #[field(id = 8)]
    note: Presence<u32>,
}

// Both Serde controls use compact positional fields. Option<Option<u32>>
// alone would conflate an absent note and a null note in JSON.
#[derive(Serialize, Deserialize)]
enum Note {
    #[serde(rename = "M")]
    Missing,
    #[serde(rename = "N")]
    Null,
    #[serde(rename = "V")]
    Value(u32),
}
type Fields = (BoundedText<16>, i64, i64, i64, i64, bool, Option<u32>, Note);

impl From<Fields> for Stock {
    fn from((key, on_hand, allocated, incoming, cents, active, count_day, note): Fields) -> Self {
        Self {
            key,
            on_hand,
            allocated,
            incoming,
            cents,
            active,
            count_day,
            note: match note {
                Note::Missing => Presence::Missing,
                Note::Null => Presence::Null,
                Note::Value(x) => Presence::Value(x),
            },
        }
    }
}

impl From<Stock> for Fields {
    fn from(row: Stock) -> Self {
        (
            row.key,
            row.on_hand,
            row.allocated,
            row.incoming,
            row.cents,
            row.active,
            row.count_day,
            match row.note {
                Presence::Missing => Note::Missing,
                Presence::Null => Note::Null,
                Presence::Value(x) => Note::Value(x),
            },
        )
    }
}

impl Stock {
    pub fn example(i: usize, changed: bool) -> Self {
        let prefix = if i % 5 == 0 { "É" } else { "P" };
        Self {
            key: BoundedText::new(&format!("{prefix}{i:08}")).unwrap(),
            on_hand: 316 + (i % 200) as i64 + 7 * i64::from(changed),
            allocated: 22,
            incoming: 10 + (i % 40) as i64,
            cents: 120_000 + i as i64 + 700 * i64::from(changed),
            active: i % 5 != 0,
            count_day: (i % 3 != 0).then_some(20_000 + i as u32),
            note: match i % 4 {
                3 => Presence::Value(if i == 3 { 0 } else { i as u32 }),
                k if (k == 2) ^ changed => Presence::Null,
                _ => Presence::Missing,
            },
        }
    }

    fn add_to(&self, sums: &mut Totals) {
        for (sum, value) in sums.iter_mut().zip(self.values()) {
            *sum += value;
        }
    }

    fn values(&self) -> Totals {
        [
            self.on_hand.into(),
            self.allocated.into(),
            self.incoming.into(),
            self.cents.into(),
            self.active.into(),
            self.count_day.is_none().into(),
            self.note.is_missing().into(),
            matches!(self.note, Presence::Null).into(),
        ]
    }
}

// Even 4096 full-range i64 values and their replacements fit exactly.
pub(super) type Totals = [i128; 8];

pub(super) fn totals<'a>(rows: impl IntoIterator<Item = &'a Stock>) -> Totals {
    let mut sums = [0; 8];
    for row in rows {
        row.add_to(&mut sums);
    }
    sums
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Scope {
    pub actor: u64,
    pub role: u8,
    pub generation: u64,
    pub day: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Grant {
    pub scope: Scope,
    pub target: Checkpoint,
    pub totals: Totals,
}

#[derive(Clone, Copy)]
pub(super) enum Policy {
    Scan,
    Adjust,
}

impl Policy {
    // Both decoders guarantee increasing in-range positions before this call.
    pub fn check<'a>(
        self,
        before: &[Stock],
        prior: &Grant,
        grant: &Grant,
        target: Checkpoint,
        live: Scope,
        changes: impl Iterator<Item = (usize, &'a Stock, &'a Stock)>,
    ) -> Result<()> {
        if live != prior.scope
            || live != grant.scope
            || target != grant.target
            || prior.target.revision.checked_add(1) != Some(target.revision)
        {
            return Err(Error::SnapshotMismatch);
        }
        let proposed = match self {
            Self::Scan => {
                let mut edits = changes.peekable();
                let mut sums = [0; 8];
                for (i, row) in before.iter().enumerate() {
                    let chosen = if let Some((_, _, new)) = edits.next_if(|e| e.0 == i) {
                        same_key(row, new)?;
                        new
                    } else {
                        row
                    };
                    chosen.add_to(&mut sums);
                }
                sums
            }
            Self::Adjust => {
                let mut sums = prior.totals;
                for (_, old, new) in changes {
                    same_key(old, new)?;
                    for ((sum, a), b) in sums.iter_mut().zip(old.values()).zip(new.values()) {
                        *sum += b - a;
                    }
                }
                sums
            }
        };
        if proposed != grant.totals {
            return Err(Error::Invalid("inventory totals"));
        }
        Ok(())
    }
}

fn same_key(old: &Stock, new: &Stock) -> Result<()> {
    if old.key != new.key {
        return Err(Error::Invalid("inventory key"));
    }
    Ok(())
}
