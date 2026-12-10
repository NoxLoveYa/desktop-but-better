use std::time::Instant;

use super::super::net::{sum, Indexed, Interfaces, Net, NetCounters, NetReader, Row};
use super::secs;

// --- network --------------------------------------------------------------------------------------------------------

fn row(flags: u8, up: bool, down: u64, out: u64) -> Row {
    Row {
        flags,
        up,
        in_octets: down,
        out_octets: out,
    }
}

#[test]
fn net_sums_hardware_interfaces_that_are_up() {
    let rows = [
        row(0b01, true, 100, 10),  // hardware, up: counted
        row(0b01, false, 500, 50), // hardware, down
        row(0b00, true, 700, 70),  // virtual
        row(0b11, true, 900, 90),  // hardware but a filter
        row(0b101, true, 1, 2),    // hardware with the connector bit: counted
    ];
    assert_eq!(sum(rows), NetCounters { down: 101, up: 12 });
}

#[test]
fn net_rate_is_the_delta_over_the_wall_time() {
    let t0 = Instant::now();
    let mut net = Net::default();
    assert_eq!(
        net.step(
            NetCounters {
                down: 1000,
                up: 100
            },
            t0
        ),
        None
    );
    let rate = net.step(
        NetCounters {
            down: 3000,
            up: 300,
        },
        secs(t0, 2),
    );
    assert_eq!(rate, Some((1000, 100)));
}

#[test]
fn net_counter_reset_restarts_the_baseline_and_shows_the_last_value() {
    let t0 = Instant::now();
    let mut net = Net::default();
    net.step(NetCounters { down: 0, up: 0 }, t0);
    let first = net.step(NetCounters { down: 2000, up: 0 }, secs(t0, 1));
    assert_eq!(first, Some((2000, 0)));
    // An interface left: the sum dropped.
    assert_eq!(
        net.step(NetCounters { down: 500, up: 0 }, secs(t0, 2)),
        first
    );
    assert_eq!(
        net.step(NetCounters { down: 1500, up: 0 }, secs(t0, 3)),
        Some((1000, 0))
    );
}

/// A fake interface table that counts how often each read is made.
#[derive(Default)]
struct FakeIfs {
    rows: Vec<Indexed>,
    table_ok: bool,
    changed: bool,
    tables: u32,
    entries: u32,
}

impl FakeIfs {
    fn new(rows: &[(u32, Row)]) -> Self {
        Self {
            rows: rows
                .iter()
                .map(|&(index, row)| Indexed { index, row })
                .collect(),
            table_ok: true,
            ..Self::default()
        }
    }
}

impl Interfaces for FakeIfs {
    fn table(&mut self) -> Option<Vec<Indexed>> {
        self.tables += 1;
        self.table_ok.then(|| self.rows.clone())
    }
    fn entry(&mut self, index: u32) -> Option<Row> {
        self.entries += 1;
        self.rows.iter().find(|r| r.index == index).map(|r| r.row)
    }
    fn changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
}

fn lan() -> Vec<(u32, Row)> {
    vec![
        (1, row(0b00, true, 7, 7)),    // loopback or tunnel: not hardware
        (4, row(0b01, true, 100, 10)), // Ethernet, up
        (7, row(0b01, false, 0, 0)),   // Wi-Fi, down
        (9, row(0b11, true, 5, 5)),    // a filter
    ]
}

#[test]
fn net_reader_reads_the_table_once_and_then_only_the_hardware_interfaces() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    for _ in 0..3 {
        assert_eq!(net.read(), Some(NetCounters { down: 100, up: 10 }));
    }
    assert_eq!(net.indexes(), [4], "hardware and up only");
    assert_eq!(net.source.tables, 1);
    assert_eq!(net.source.entries, 3, "one interface per tick");
}

#[test]
fn net_reader_finds_an_interface_that_comes_up_through_the_change_notice() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    net.source.rows[2].row = row(0b01, true, 40, 4);
    assert_eq!(net.read(), Some(NetCounters { down: 100, up: 10 }));
    net.source.changed = true;
    assert_eq!(net.read(), Some(NetCounters { down: 140, up: 14 }));
    assert_eq!(net.indexes(), [4, 7]);
}

#[test]
fn net_reader_rebuilds_when_a_listed_interface_goes_down() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    net.source.rows[1].row = row(0b01, false, 100, 10);
    assert_eq!(net.read(), Some(NetCounters::default()));
    assert_eq!(net.read(), Some(NetCounters::default()));
    assert!(net.indexes().is_empty());
    assert_eq!(net.source.tables, 2);
}

#[test]
fn net_reader_rebuilds_the_list_after_a_change_notice() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    // A USB adapter is plugged in.
    net.source.rows.push(Indexed {
        index: 12,
        row: row(0b01, true, 1000, 100),
    });
    assert_eq!(
        net.read().map(|c| c.down),
        Some(100),
        "not seen before the notice"
    );
    net.source.changed = true;
    assert_eq!(
        net.read(),
        Some(NetCounters {
            down: 1100,
            up: 110
        })
    );
    assert_eq!(net.indexes(), [4, 12]);
    assert_eq!(net.source.tables, 2);
    net.read();
    assert_eq!(net.source.tables, 2, "one notice, one rebuild");
}

#[test]
fn net_reader_rebuilds_when_a_listed_interface_vanishes() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    net.source.rows.retain(|r| r.index != 4);
    // The read that finds the hole skips the interface; the next one rebuilds the list.
    assert_eq!(net.read(), Some(NetCounters::default()));
    assert_eq!(net.read(), Some(NetCounters::default()));
    assert!(net.indexes().is_empty());
    assert_eq!(net.source.tables, 2);
}

#[test]
fn net_reader_without_a_table_gives_nothing_and_retries_at_the_next_read() {
    let mut ifs = FakeIfs::new(&lan());
    ifs.table_ok = false;
    let mut net = NetReader::new(ifs);
    assert_eq!(net.read(), None);
    net.source.table_ok = true;
    assert!(net.read().is_some());
    assert_eq!(net.source.tables, 2);
}

#[test]
fn net_reader_keeps_the_old_list_when_a_rebuild_fails() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    net.source.table_ok = false;
    net.source.changed = true;
    assert_eq!(net.read(), Some(NetCounters { down: 100, up: 10 }));
    assert_eq!(net.indexes(), [4]);
}
