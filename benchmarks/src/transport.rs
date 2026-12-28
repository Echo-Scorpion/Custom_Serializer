//! Cost of one ordered delivery and a one-byte acknowledgment on loopback.
//! Connect once per format. Always compare against ordinary encoded bytes.
use super::{shared::Timed, Batch, Format, Item, Study, FORMATS};
use crate::shared::{case, project, source};
use custom_serializer::{PreparedBatch, RowSelection};
use std::{
    hint::black_box,
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    ops::Range,
    thread,
    time::Duration,
};

const ACK: [u8; 1] = [1];

fn connect<'scope>(expected: Vec<u8>, scope: &'scope thread::Scope<'scope, '_>) -> TcpStream {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let timeout = Duration::from_secs(30);
    let sender = TcpStream::connect_timeout(&listener.local_addr().unwrap(), timeout).unwrap();
    let (mut reader, _) = listener.accept().unwrap();
    for socket in [&sender, &reader] {
        socket.set_nodelay(true).unwrap();
        socket.set_read_timeout(Some(timeout)).unwrap();
        socket.set_write_timeout(Some(timeout)).unwrap();
    }
    scope.spawn(move || {
        let mut bytes = vec![0; expected.len()];
        loop {
            let n = reader.read(&mut bytes).unwrap();
            if n == 0 {
                break;
            }
            reader.read_exact(&mut bytes[n..]).unwrap();
            assert_eq!(bytes, expected);
            reader.write_all(&ACK).unwrap();
        }
    });
    sender
}

struct Route {
    format: Format,
    ready: Batch,
    complete: Vec<u8>,
    socket: TcpStream,
}

impl Route {
    fn deliver(&self, send: impl FnOnce(&mut &TcpStream)) {
        let mut socket = &self.socket;
        send(&mut socket);
        let mut ack = [0];
        socket.read_exact(&mut ack).unwrap();
        assert_eq!(ack, ACK);
    }
}

// A real range uses offsets at both endpoints, including in the controls.
enum Pick {
    Span(Range<usize>),
    List(Vec<usize>),
}

impl Pick {
    fn positions(&self) -> Vec<usize> {
        match self {
            Self::Span(range) => range.clone().collect(),
            Self::List(order) => order.clone(),
        }
    }

    fn borrow<'a>(&'a self, batch: &'a PreparedBatch) -> RowSelection<'a> {
        match self {
            Self::Span(r) => batch.select_range(r.clone()),
            Self::List(order) => batch.select(order),
        }
        .unwrap()
    }

    fn copy(&self, batch: &Batch, out: &mut Vec<u8>) {
        match (self, batch) {
            (Self::List(order), _) => batch.select(order, out),
            (Self::Span(r), Batch::Wire(rows)) => rows.copy_range_into(r.clone(), out).unwrap(),
            (Self::Span(r), Batch::Control(parts)) => {
                let body = parts.bytes(r.clone());
                out.clear();
                if parts.json {
                    out.push(b'[');
                    if !r.is_empty() {
                        out.extend_from_slice(body.strip_suffix(b",").unwrap());
                    }
                    out.push(b']');
                } else {
                    *out = postcard::to_extend(&r.len(), std::mem::take(out)).unwrap();
                    out.extend_from_slice(body);
                }
            }
        }
    }
}

fn group<'a>(
    routes: &'a [Route],
    rows: &'a [Item<'_>],
    selected: &'a [Item<'_>],
    pick: &'a Pick,
    stage: &str,
) -> Vec<Timed<'a>> {
    let mut cases = Vec::new();
    for route in routes {
        let size = route.complete.len() + ACK.len();
        let name = route.format.name();
        let mut bytes = vec![0; route.complete.len()];
        let capture = stage == "capture";
        match stage {
            "fresh" => cases.push(case(name, size, move || {
                route.format.write(black_box(selected), &mut bytes);
                route.deliver(|socket| socket.write_all(&bytes).unwrap());
            })),
            "packet" => cases.push(case(name, size, move || {
                route.deliver(|socket| socket.write_all(black_box(&route.complete)).unwrap());
            })),
            "capture" | "send" => {
                cases.push(case(name, size, move || {
                    let fresh = capture.then(|| route.format.prepare(black_box(rows)));
                    black_box(pick).copy(fresh.as_ref().unwrap_or(&route.ready), &mut bytes);
                    route.deliver(|socket| socket.write_all(&bytes).unwrap());
                }));
                let vector = match route.format {
                    Format::General => "general_vectored",
                    Format::Compact => "compact_vectored",
                    _ => continue,
                };
                cases.push(case(vector, size, move || {
                    let fresh = capture.then(|| route.format.prepare(black_box(rows)));
                    let Batch::Wire(source) = fresh.as_ref().unwrap_or(&route.ready) else {
                        unreachable!()
                    };
                    let page = black_box(pick).borrow(source);
                    route.deliver(|socket| page.write_to(socket).unwrap());
                }));
            }
            _ => unreachable!(),
        }
    }
    cases
}

fn compare(study: &Study, rows: &[Item<'_>], order: &str, pick: Pick) {
    let selected = pick
        .positions()
        .iter()
        .map(|&i| rows[i].clone())
        .collect::<Vec<_>>();
    thread::scope(|scope| {
        let routes = FORMATS.map(|format| {
            let complete = format.encode(&selected);
            let ready = format.prepare(rows);
            let mut check = Vec::new();
            pick.copy(&ready, &mut check);
            assert_eq!(check, complete);
            if let Batch::Wire(source) = &ready {
                check.clear();
                pick.borrow(source).write_to(&mut check).unwrap();
                assert_eq!(check, complete);
            }
            let socket = connect(complete.clone(), scope);
            Route {
                format,
                ready,
                complete,
                socket,
            }
        });
        let mut stages = ["fresh", "send", "capture", "packet"];
        stages.rotate_left(study.trial % 4);
        for stage in stages {
            let cases = group(&routes, rows, &selected, &pick, stage);
            study.time(
                selected.len(),
                "transport",
                &format!("{stage}_{order}"),
                cases,
            );
        }
    });
}

pub(super) fn exercise(study: &Study, n: usize) {
    let input = source(2 * n);
    let rows = project(&input);
    compare(study, &rows, "range", Pick::Span(n / 2..n / 2 + n));
    compare(
        study,
        &rows,
        "scattered",
        Pick::List((0..n).map(|i| (197 * i + 53) % rows.len()).collect()),
    );
    compare(
        study,
        &rows,
        "repeated",
        Pick::List((0..n).map(|i| i % (n.min(8))).collect()),
    );
}

#[test]
fn every_reply_acknowledges_the_complete_ordered_page() {
    exercise(&Study::new(true, false), 37);
}
