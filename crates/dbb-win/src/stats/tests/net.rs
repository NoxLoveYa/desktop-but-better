use std::time::Instant;

use super::super::net::{Indexed, Interfaces, Net, NetCounters, NetReader, Row};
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

fn grew(down: u64, up: u64) -> Option<NetCounters> {
    Some(NetCounters { down, up })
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

    /// The row of interface `index` as the system holds it now.
    fn set(&mut self, index: u32, row: Row) {
        self.rows.iter_mut().find(|r| r.index == index).unwrap().row = row;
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
    assert_eq!(net.read(), grew(0, 0), "the first read is the baseline");
    // Only Ethernet counts: the virtual adapter and the filter move too.
    net.source.set(4, row(0b01, true, 160, 16));
    net.source.set(1, row(0b00, true, 700, 70));
    net.source.set(9, row(0b11, true, 500, 50));
    assert_eq!(net.read(), grew(60, 6));
    assert_eq!(net.read(), grew(60, 6), "nothing moved");
    assert_eq!(net.indexes(), [4], "hardware and up only");
    assert_eq!(net.source.tables, 1);
    assert_eq!(net.source.entries, 3, "one interface per tick");
}

#[test]
fn net_reader_finds_an_interface_that_comes_up_through_the_change_notice() {
    let t0 = Instant::now();
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    let mut rate = Net::default();
    assert_eq!(rate.step(net.read().unwrap(), t0), None);
    // Ethernet moves 1000 bytes down in the second; the Wi-Fi comes up with the 40 GB it counted since the boot.
    net.source.set(4, row(0b01, true, 1100, 110));
    net.source
        .set(7, row(0b01, true, 40_000_000_000, 4_000_000_000));
    assert_eq!(net.read(), grew(1000, 100), "not seen before the notice");
    net.source.changed = true;
    assert_eq!(
        rate.step(net.read().unwrap(), secs(t0, 1)),
        Some((1000, 100)),
        "no spike from the counters the new interface brought"
    );
    assert_eq!(net.indexes(), [4, 7]);
    // Both move from now on.
    net.source.set(4, row(0b01, true, 1300, 130));
    net.source
        .set(7, row(0b01, true, 40_000_000_500, 4_000_000_050));
    assert_eq!(rate.step(net.read().unwrap(), secs(t0, 2)), Some((700, 70)));
}

#[test]
fn net_reader_rebuilds_when_a_listed_interface_goes_down() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    net.source.set(4, row(0b01, false, 100, 10));
    assert_eq!(net.read(), grew(0, 0));
    assert_eq!(net.read(), grew(0, 0));
    assert!(net.indexes().is_empty());
    assert_eq!(net.source.tables, 2);
}

#[test]
fn net_reader_keeps_what_an_interface_moved_when_it_goes_away() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    net.source.set(4, row(0b01, true, 150, 15));
    assert_eq!(net.read(), grew(50, 5));
    net.source.set(4, row(0b01, false, 150, 15));
    assert_eq!(net.read(), grew(50, 5), "the sum does not drop");
    // It comes back with a counter that kept counting: its first read is a new baseline.
    net.source.set(4, row(0b01, true, 5000, 500));
    net.source.changed = true;
    assert_eq!(net.read(), grew(50, 5));
    net.source.set(4, row(0b01, true, 5010, 501));
    assert_eq!(net.read(), grew(60, 6));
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
    net.source.set(4, row(0b01, true, 130, 13));
    assert_eq!(net.read(), grew(30, 3), "not seen before the notice");
    net.source.changed = true;
    assert_eq!(
        net.read(),
        grew(30, 3),
        "the adapter's own counters are no growth"
    );
    assert_eq!(net.indexes(), [4, 12]);
    assert_eq!(net.source.tables, 2);
    net.source.set(12, row(0b01, true, 1400, 140));
    assert_eq!(net.read(), grew(430, 43));
    assert_eq!(net.source.tables, 2, "one notice, one rebuild");
}

#[test]
fn net_reader_rebuilds_when_a_listed_interface_vanishes() {
    let mut net = NetReader::new(FakeIfs::new(&lan()));
    net.read();
    net.source.rows.retain(|r| r.index != 4);
    // The read that finds the hole skips the interface; the next one rebuilds the list.
    assert_eq!(net.read(), grew(0, 0));
    assert_eq!(net.read(), grew(0, 0));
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
    net.source.set(4, row(0b01, true, 120, 12));
    assert_eq!(net.read(), grew(20, 2));
    assert_eq!(net.indexes(), [4]);
}
