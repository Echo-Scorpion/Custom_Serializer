use super::{
    buffer,
    controls::Control,
    stock::{Grant, Policy, Scope, Stock},
    Change, MAX_BYTES,
};
use custom_serializer::{Checkpoint, Delta, Error, Layout, Limits, Refresh, Result, Snapshot};

const MAX_ROWS: usize = 4096;

fn limits() -> Limits {
    Limits {
        max_frame_bytes: MAX_BYTES,
        max_rows: MAX_ROWS,
        max_cells: 8 * MAX_ROWS,
        max_fields: 8,
        max_value_bytes: 16,
        max_row_storage: MAX_ROWS * size_of::<Stock>(),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Codec {
    Serde(Control),
    General,
}

impl Codec {
    pub fn name(self) -> &'static str {
        match self {
            Self::Serde(Control::Json) => "json",
            Self::Serde(Control::Postcard) => "postcard",
            Self::General => "general",
        }
    }

    pub fn seed(self, snapshot: &Snapshot<Stock>) -> Vec<u8> {
        match self {
            Self::Serde(control) => {
                let header = (snapshot.stream(), snapshot.revision());
                control
                    .write(&(header, snapshot.rows()), &mut buffer())
                    .to_vec()
            }
            Self::General => snapshot.encode(Layout::General).unwrap(),
        }
    }

    pub fn write<'a>(
        self,
        base: Checkpoint,
        next: u64,
        changes: &[Change],
        out: &'a mut Vec<u8>,
    ) -> &'a [u8] {
        match self {
            Self::Serde(control) => {
                let header = (base.stream, base.revision, next, base.count);
                control.write(&(header, changes), out)
            }
            Self::General => {
                Delta::encode_changes_into(base, next, changes, out, limits()).unwrap();
                out
            }
        }
    }
}

enum Page {
    Serde(Control, Vec<Stock>, Vec<Change>),
    General(Snapshot<Stock>, Vec<Stock>),
}

pub(super) struct Client {
    page: Page,
    pub approved: Grant,
}

impl Client {
    pub fn load(
        codec: Codec,
        seed: &[u8],
        ordered: &[Stock],
        grant: Grant,
        live: Scope,
    ) -> Result<Self> {
        let target = grant.target;
        if live != grant.scope || target.count != ordered.len() || target.count > MAX_ROWS {
            return Err(Error::SnapshotMismatch);
        }
        let page = match codec {
            Codec::General => Page::General(
                Snapshot::decode_with_limits(target.stream, seed, limits())?,
                Vec::new(),
            ),
            Codec::Serde(control) => {
                let mut rows = Vec::with_capacity(target.count);
                control.read(
                    seed,
                    (target.stream, target.revision),
                    &mut rows,
                    target.count,
                )?;
                Page::Serde(control, rows, Vec::new())
            }
        };
        let client = Self {
            page,
            approved: grant,
        };
        if client.checkpoint() != target
            || !client
                .rows()
                .iter()
                .map(|r| r.key)
                .eq(ordered.iter().map(|r| r.key))
            || super::stock::totals(client.rows()) != grant.totals
        {
            return Err(Error::SnapshotMismatch);
        }
        Ok(client)
    }

    pub fn checkpoint(&self) -> Checkpoint {
        match &self.page {
            Page::General(snapshot, _) => snapshot.checkpoint(),
            Page::Serde(_, _, _) => self.approved.target,
        }
    }

    pub fn rows(&self) -> &[Stock] {
        match &self.page {
            Page::General(snapshot, _) => snapshot.rows(),
            Page::Serde(_, rows, _) => rows,
        }
    }

    pub fn apply(&mut self, bytes: &[u8], grant: Grant, live: Scope, policy: Policy) -> Result<()> {
        let prior = &self.approved;
        match &mut self.page {
            Page::General(snapshot, spare) => {
                snapshot.refresh_checked(bytes, spare, limits(), |pending| {
                    if pending.kind() == Refresh::Full {
                        return Err(Error::Invalid("delta required"));
                    }
                    policy.check(
                        pending.before().rows(),
                        prior,
                        &grant,
                        pending.target(),
                        live,
                        pending.changes(),
                    )
                })?;
            }
            Page::Serde(control, rows, staged) => {
                let base = prior.target;
                let next = grant.target.revision;
                control.read(
                    bytes,
                    (base.stream, base.revision, next, base.count),
                    staged,
                    base.count,
                )?;
                let mut min = 0;
                for &(index, _) in staged.iter() {
                    if index < min || index >= base.count {
                        return Err(Error::Invalid("change positions"));
                    }
                    min = index + 1;
                }
                policy.check(
                    rows,
                    prior,
                    &grant,
                    Checkpoint {
                        revision: next,
                        ..base
                    },
                    live,
                    staged.iter().map(|(i, row)| (*i, &rows[*i], row)),
                )?;
                for (index, row) in staged.drain(..) {
                    rows[index] = row;
                }
            }
        }
        self.approved = grant;
        Ok(())
    }
}
