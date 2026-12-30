use std::sync::atomic::AtomicBool;

use super::*;

const START: i64 = 1_700_000_000;

/// A table of tries that fails every call while `down` is set.
struct Flaky {
    inner: Local,
    down: AtomicBool,
}

impl Flaky {
    fn up(&self) -> Result<(), SourceError> {
        if self.down.load(Ordering::SeqCst) {
            Err(SourceError::unavailable("the table is down"))
        } else {
            Ok(())
        }
    }
}

impl Table<Tries> for Flaky {
    fn load(&self) -> Result<Snapshot<Tries>, SourceError> {
        self.up()?;
        self.inner.load()
    }

    fn get(&self, key: &str) -> Result<Option<Tries>, SourceError> {
        self.up()?;
        self.inner.get(key)
    }

    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, Tries>) -> Result<(), SourceError> {
        self.up()?;
        self.inner.update_one(key, make)
    }

    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        self.up()?;
        self.inner.remove(key)
    }

    fn remove_where(
        &self,
        condition: &mut dyn FnMut(&Tries) -> bool,
    ) -> Result<usize, SourceError> {
        self.up()?;
        self.inner.remove_where(condition)
    }
}

/// A throttle and the clock it reads, counting in the process or on a table of its own.
struct Rig {
    throttle: Throttle,
    clock: Arc<AtomicI64>,
    table: Option<Arc<Flaky>>,
}

#[derive(Clone, Copy, Debug)]
enum Counts {
    Process,
    Shared,
}

const BOTH: [Counts; 2] = [Counts::Process, Counts::Shared];

fn rig(counts: Counts, limits: ThrottleLimits) -> Rig {
    let clock = Arc::new(AtomicI64::new(START));
    let reader = clock.clone();
    let mut throttle = Throttle::new(limits).clock(move || reader.load(Ordering::SeqCst));
    let mut table = None;
    if let Counts::Shared = counts {
        let shared = Arc::new(Flaky {
            inner: Local::default(),
            down: AtomicBool::new(false),
        });
        throttle = throttle.shared(shared.clone());
        table = Some(shared);
    }
    Rig {
        throttle,
        clock,
        table,
    }
}

impl Rig {
    fn at(&self, unix: i64) {
        self.clock.store(unix, Ordering::SeqCst);
    }

    fn try_from(&self, address: Option<&str>, who: Subject<'_>) -> Result<Attempt, Refused> {
        let address = address.map(|text| text.parse().expect("an address"));
        self.throttle.begin(Origin::new(address), who)
    }

    /// How many tries pass, each dropped (a failure), up to `most`.
    fn failures(&self, address: Option<&str>, who: Subject<'_>, most: usize) -> usize {
        (0..most)
            .take_while(|_| self.try_from(address, who).is_ok())
            .count()
    }

    fn refusal(&self, address: Option<&str>, who: Subject<'_>) -> Limit {
        self.try_from(address, who).expect_err("refused").limit
    }

    /// How many records the counts are held in.
    fn records(&self) -> usize {
        match &self.table {
            Some(table) => table.inner.len(),
            None => self.throttle.records(),
        }
    }

    /// How many records of addresses, networks and accounts: what `records_most` bounds.
    fn bounded(&self) -> usize {
        let snapshot = match &self.table {
            Some(table) => table.inner.load().unwrap(),
            None => self.throttle.local.load().unwrap(),
        };
        snapshot
            .records
            .iter()
            .filter(|record| {
                ["addr:", "net:", "all:"]
                    .iter()
                    .any(|kind| record.key.starts_with(kind))
            })
            .count()
    }
}

fn limits() -> ThrottleLimits {
    ThrottleLimits::DEFAULT
}

const ANA: Subject<'static> = Subject::Account("ana");

#[test]
fn per_account_and_per_address_hold_at_their_edges() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 100), 5, "{counts:?}");
        let refused = rig.try_from(Some("10.0.0.9"), ANA).unwrap_err();
        assert_eq!(refused.limit, Limit::Account);
        assert_eq!(refused.answer_in, Duration::from_secs(2), "refusal_s");
        // One account however it is written, and an IPv4-mapped address is the IPv4 one.
        assert_eq!(
            rig.refusal(Some("10.0.0.9"), Subject::Account(" ANA ")),
            Limit::Account
        );
        assert_eq!(rig.refusal(Some("::ffff:10.0.0.9"), ANA), Limit::Account);
        assert_eq!(
            rig.failures(Some("10.0.0.9"), Subject::Account("ben"), 100),
            5
        );
        assert_eq!(
            rig.refusal(Some("10.0.0.9"), Subject::Account("cy")),
            Limit::Address,
            "the eleventh at any account"
        );
        // Another address, and other methods, count apart.
        assert_eq!(rig.failures(Some("10.0.0.8"), ANA, 100), 5);
        assert_eq!(
            rig.failures(Some("10.0.0.9"), Subject::Certificate, 100),
            10
        );
        assert_eq!(rig.failures(Some("10.0.0.9"), Subject::Passkey, 100), 10);
        assert_eq!(
            rig.refusal(Some("10.0.0.9"), Subject::Passkey),
            Limit::Address
        );
    }
}

#[test]
fn a_failure_counts_for_the_window_and_no_longer() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 100), 5);
        rig.at(START + 899);
        assert_eq!(
            rig.refusal(Some("10.0.0.9"), ANA),
            Limit::Account,
            "{counts:?}"
        );
        rig.at(START + 900);
        assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 100), 5);

        // A record with a fresher try is kept by the sweep, and its old tries leave at the
        // same edge.
        let rig = self::rig(counts, limits());
        assert_eq!(rig.failures(Some("10.0.0.7"), ANA, 4), 4);
        rig.at(START + 100);
        assert_eq!(rig.failures(Some("10.0.0.7"), ANA, 1), 1);
        rig.at(START + 899);
        assert_eq!(rig.refusal(Some("10.0.0.7"), ANA), Limit::Account);
        rig.at(START + 900);
        assert_eq!(rig.failures(Some("10.0.0.7"), ANA, 100), 4, "{counts:?}");
    }
}

#[test]
fn an_ipv6_client_is_its_64_and_its_48_has_a_larger_budget() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        assert_eq!(
            rig.failures(Some("2001:db8::1"), Subject::Certificate, 100),
            10
        );
        assert_eq!(
            rig.refusal(Some("2001:db8::ffff:2"), Subject::Certificate),
            Limit::Address,
            "one /64"
        );
        // Forty more /64s of the same /48 make fifty.
        for net in 1..=4 {
            let address = format!("2001:db8:0:{net}::1");
            assert_eq!(
                rig.failures(Some(&address), Subject::Certificate, 100),
                10,
                "{counts:?}"
            );
        }
        assert_eq!(
            rig.refusal(Some("2001:db8:0:5::1"), Subject::Certificate),
            Limit::Network
        );
        // Another /48, and another method, count apart.
        assert_eq!(
            rig.failures(Some("2001:db8:1::1"), Subject::Certificate, 100),
            10
        );
        assert_eq!(
            rig.failures(Some("2001:db8:0:5::1"), Subject::Passkey, 100),
            10
        );
    }
}

#[test]
fn an_account_from_everywhere_waits_longer_and_longer_then_is_refused() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        let waits: Vec<u64> = (0..100)
            .map(|n| {
                rig.try_from(Some(&format!("10.0.{}.{}", n / 200, n % 200)), ANA)
                    .expect("let through")
                    .wait
                    .as_secs()
            })
            .collect();
        assert_eq!(waits[..7], [0, 0, 0, 0, 2, 4, 6], "{counts:?}");
        assert_eq!(waits[99], 30, "slow_most_s");
        assert_eq!(rig.refusal(Some("10.1.0.1"), ANA), Limit::AccountAll);
        // Another account is neither slowed nor refused.
        let other = rig
            .try_from(Some("10.1.0.1"), Subject::Account("ben"))
            .unwrap();
        assert_eq!(other.wait, Duration::ZERO);
    }
}

#[test]
fn visitors_of_unknown_address_share_one_budget_and_per_account_among_them() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        assert_eq!(rig.failures(None, ANA, 100), 5, "{counts:?}");
        assert_eq!(rig.refusal(None, ANA), Limit::Account);
        assert_eq!(rig.failures(None, Subject::Certificate, 200), 100);
        assert_eq!(rig.refusal(None, Subject::Certificate), Limit::Unknown);
        // A known address is not among them.
        assert_eq!(
            rig.failures(Some("10.0.0.9"), Subject::Certificate, 100),
            10
        );
    }
}

#[test]
fn a_person_has_five_later_steps_a_window_and_twenty_a_day() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        let mut at = START;
        for _ in 0..4 {
            rig.at(at);
            assert_eq!(
                (0..10)
                    .take_while(|_| rig.throttle.begin_step("id-ana").is_ok())
                    .count(),
                5,
                "{counts:?}"
            );
            assert_eq!(
                rig.throttle.begin_step("id-ana").unwrap_err().limit,
                Limit::Person
            );
            at += 900;
        }
        rig.at(at);
        assert_eq!(
            rig.throttle.begin_step("id-ana").unwrap_err().limit,
            Limit::PersonDay
        );
        assert!(rig.throttle.begin_step("id-ben").is_ok());
        rig.throttle.clear_person("id-ana").unwrap();
        assert!(
            rig.throttle.begin_step("id-ana").is_ok(),
            "an administrator's unlock"
        );
        rig.at(START + 86_400);
        rig.throttle.clear_person("id-ana").unwrap();
        assert_eq!(
            (0..10)
                .take_while(|_| rig.throttle.begin_step("id-ana").is_ok())
                .count(),
            5
        );
    }
}

#[test]
fn a_success_and_a_try_nobody_judged_are_taken_back() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        for _ in 0..50 {
            let attempt = rig.try_from(Some("10.0.0.9"), ANA).unwrap();
            rig.throttle.succeeded(attempt);
            let attempt = rig.try_from(Some("10.0.0.9"), ANA).unwrap();
            rig.throttle.not_judged(attempt);
            let step = rig.throttle.begin_step("id-ana").unwrap();
            rig.throttle.not_judged(step);
        }
        assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 100), 5, "{counts:?}");
        assert_eq!(
            (0..10)
                .take_while(|_| rig.throttle.begin_step("id-ana").is_ok())
                .count(),
            5
        );
    }
}

#[test]
fn tries_made_at_once_never_pass_together() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        let passed: usize = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..40)
                .map(|_| scope.spawn(|| usize::from(rig.try_from(Some("10.0.0.9"), ANA).is_ok())))
                .collect();
            threads
                .into_iter()
                .map(|t| t.join().expect("a thread"))
                .sum()
        });
        assert_eq!(passed, 5, "{counts:?}");
        let passed: usize = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..40)
                .map(|n| {
                    let rig = &rig;
                    scope.spawn(move || {
                        let address = format!("10.9.0.{n}");
                        usize::from(
                            rig.try_from(Some(&address), Subject::Account("ben"))
                                .is_ok(),
                        )
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|t| t.join().expect("a thread"))
                .sum()
        });
        assert_eq!(passed, 40);
    }
}

#[test]
fn a_known_device_signs_in_while_its_account_is_guessed_from_a_hundred_addresses() {
    let devices = Devices::new(
        b"a key the host keeps for its device marks",
        Duration::from_secs(86_400 * 30),
    )
    .unwrap();
    for counts in BOTH {
        let rig = rig(counts, limits());
        let mark = devices.mark("Ana", 7, START - 60);
        let device = devices
            .known(&mark, "ana", 7, START)
            .expect("a mark it made");
        for n in 0..100 {
            let address = format!("192.0.2.{n}");
            // Each guesser keeps under per_account and per_address.
            let _ = rig.try_from(Some(&address), ANA);
        }
        assert_eq!(
            rig.refusal(Some("198.51.100.1"), ANA),
            Limit::AccountAll,
            "{counts:?}"
        );
        // The owner's device, from an address the guessers used or any other.
        let address = "192.0.2.1".parse().ok();
        let attempt = rig
            .throttle
            .begin(Origin::new(address).device(&device), ANA)
            .expect("the owner's device gets in");
        assert_eq!(attempt.wait, Duration::ZERO, "and is not slowed");
        rig.throttle.succeeded(attempt);
        // A device has five tries of its own, which nothing else touches.
        let origin = Origin::new("203.0.113.9".parse().ok()).device(&device);
        assert_eq!(
            (0..10)
                .take_while(|_| rig.throttle.begin(origin, ANA).is_ok())
                .count(),
            5
        );
        assert_eq!(
            rig.throttle.begin(origin, ANA).unwrap_err().limit,
            Limit::Device
        );
        // A mark for another account is no device of this one.
        let bens = devices
            .known(&devices.mark("ben", 1, START), "ben", 1, START)
            .unwrap();
        assert_eq!(
            rig.throttle
                .begin(Origin::new("203.0.113.9".parse().ok()).device(&bens), ANA)
                .unwrap_err()
                .limit,
            Limit::AccountAll
        );
    }
}

#[test]
fn a_mark_of_an_older_generation_or_another_key_is_nobodys() {
    let lasts = Duration::from_secs(3_600);
    let devices = Devices::new(b"a key the host keeps for its device marks", lasts).unwrap();
    let mark = devices.mark("ana", 3, START);
    assert!(devices.known(&mark, "ana", 3, START).is_some());
    assert!(devices.known(&mark, " ANA ", 3, START + 3_599).is_some());
    assert!(
        devices.known(&mark, "ana", 3, START + 3_600).is_none(),
        "lasted"
    );
    assert!(
        devices.known(&mark, "ana", 4, START).is_none(),
        "a newer generation"
    );
    assert!(
        devices.known(&mark, "ben", 3, START).is_none(),
        "another account"
    );
    let other = Devices::new(b"another key altogether, of any length", lasts).unwrap();
    assert!(other.known(&mark, "ana", 3, START).is_none());
    let mut bytes = data_encoding::BASE64URL_NOPAD
        .decode(mark.as_bytes())
        .unwrap();
    bytes[0] ^= 1;
    let forged = data_encoding::BASE64URL_NOPAD.encode(&bytes);
    assert!(devices.known(&forged, "ana", 3, START).is_none());
    assert!(devices.known("not a mark", "ana", 3, START).is_none());
    assert_ne!(devices.mark("ana", 3, START), mark, "each device its own");
    assert!(!format!("{devices:?}").contains("a key the host"));
}

#[test]
fn the_bound_holds_under_a_hundred_thousand_ipv6_networks_and_keeps_refusing_records() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        // A record refusing somebody, made first, so it is the oldest.
        assert_eq!(
            rig.failures(Some("10.0.0.9"), Subject::Certificate, 100),
            10
        );
        for n in 0..100_000u32 {
            rig.at(START + i64::from(n / 1_000));
            let address = IpAddr::V6(Ipv6Addr::new(
                0x2001,
                0x0db8 + (n >> 16) as u16,
                n as u16,
                0,
                0,
                0,
                0,
                1,
            ));
            let _ = rig
                .throttle
                .begin(Origin::new(Some(address)), Subject::Certificate);
        }
        assert!(rig.bounded() <= 10_000, "{counts:?}: {}", rig.bounded());
        // The overflow and unknown records, one a method, come on top.
        assert!(rig.records() <= 10_000 + 6, "{counts:?}: {}", rig.records());
        assert_eq!(
            rig.refusal(Some("10.0.0.9"), Subject::Certificate),
            Limit::Address,
            "{counts:?}: the refusing record is kept"
        );
    }
}

#[test]
fn a_table_full_of_refusing_records_lets_a_new_address_in_slowly_and_never_a_device_out() {
    let devices = Devices::new(
        b"a key the host keeps for its device marks",
        Duration::from_secs(3_600),
    )
    .unwrap();
    let mark = devices.mark("ana", 1, START);
    let device = devices.known(&mark, "ana", 1, START).unwrap();
    for counts in BOTH {
        let mut few = limits();
        few.records_most = 20;
        let rig = rig(counts, few);
        for n in 0..20 {
            let address = format!("10.0.0.{n}");
            assert_eq!(
                rig.failures(Some(&address), Subject::Certificate, 100),
                10,
                "{counts:?}"
            );
        }
        assert_eq!(rig.records(), 20);
        // Every record refuses somebody: new addresses share the overflow record's budget.
        assert_eq!(
            rig.failures(Some("10.0.1.1"), Subject::Certificate, 100),
            100
        );
        assert_eq!(
            rig.refusal(Some("10.0.1.2"), Subject::Certificate),
            Limit::Unknown
        );
        let attempt = rig
            .throttle
            .begin(Origin::new("10.0.1.3".parse().ok()).device(&device), ANA)
            .expect("a known device is never affected");
        rig.throttle.succeeded(attempt);
        for n in 0..20 {
            let address = format!("10.0.0.{n}");
            assert_eq!(
                rig.refusal(Some(&address), Subject::Certificate),
                Limit::Address
            );
        }
    }
}

#[test]
fn a_full_table_makes_room_from_its_oldest_records_without_waiting_for_the_window() {
    for counts in BOTH {
        let mut few = limits();
        few.records_most = 20;
        let rig = rig(counts, few);
        // People's later steps are not among the bounded, and take nobody's room.
        for n in 0..40 {
            drop(rig.throttle.begin_step(&format!("id-{n}")).unwrap());
        }
        for n in 0..20 {
            rig.at(START + n);
            let address = format!("10.0.0.{n}");
            assert_eq!(
                rig.failures(Some(&address), Subject::Certificate, 1),
                1,
                "{counts:?}"
            );
        }
        assert_eq!(rig.bounded(), 20, "{counts:?}");
        // One failure each refuses nobody: the oldest go, and a new address has its own budget.
        rig.at(START + 60);
        assert_eq!(
            rig.failures(Some("10.0.1.1"), Subject::Certificate, 100),
            10,
            "{counts:?}: its own, not the overflow's hundred"
        );
        assert_eq!(
            rig.refusal(Some("10.0.1.1"), Subject::Certificate),
            Limit::Address
        );
        assert!(rig.bounded() <= 20, "{counts:?}: {}", rig.bounded());
        assert_eq!(
            rig.failures(Some("10.0.0.19"), Subject::Certificate, 100),
            9
        );
    }
}

#[test]
fn held_tries_are_capped_and_a_refused_one_is_not_counted() {
    for counts in BOTH {
        let mut slow = limits();
        slow.slow_after = 0;
        slow.held_most = 2;
        let rig = rig(counts, slow);
        let first = rig.try_from(Some("10.0.0.1"), ANA).unwrap();
        let second = rig.try_from(Some("10.0.0.2"), ANA).unwrap();
        assert!(!first.wait.is_zero() && !second.wait.is_zero());
        let refused = rig.try_from(Some("10.0.0.3"), ANA).unwrap_err();
        assert_eq!(refused.limit, Limit::Held, "{counts:?}");
        assert_eq!(refused.answer_in, Duration::ZERO);
        assert_eq!(refused.clears_in, Duration::from_secs(30), "slow_most_s");
        drop(first);
        rig.throttle.succeeded(second);
        // Nothing refused for being held was counted: the address has its five.
        let mut kept = Vec::new();
        for _ in 0..5 {
            kept.push(rig.try_from(Some("10.0.0.3"), ANA).unwrap());
            if kept.len() == 2 {
                kept.clear();
            }
        }
        drop(kept);
        assert_eq!(rig.refusal(Some("10.0.0.3"), ANA), Limit::Account);
    }
}

#[test]
fn a_table_that_fails_counts_in_the_process() {
    let rig = rig(Counts::Shared, limits());
    let table = rig.table.clone().unwrap();
    table.down.store(true, Ordering::SeqCst);
    assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 100), 5);
    assert_eq!(rig.refusal(Some("10.0.0.9"), ANA), Limit::Account);
    assert_eq!(table.inner.len(), 0);
    assert!(rig.throttle.records() > 0, "counted here");
    // An attempt counted here is taken back here, whatever the table does meanwhile.
    let attempt = rig.try_from(Some("10.0.0.8"), ANA).unwrap();
    table.down.store(false, Ordering::SeqCst);
    rig.throttle.not_judged(attempt);
    assert_eq!(rig.failures(Some("10.0.0.7"), ANA, 100), 5);
    assert!(table.inner.len() > 0, "counted on the table again");
}

#[test]
fn the_records_keep_digests_and_times_and_no_name() {
    let rig = rig(Counts::Shared, limits());
    let _ = rig.try_from(Some("10.0.0.9"), Subject::Account("ana@example.org"));
    let step = rig.throttle.begin_step("id-ana").unwrap();
    drop(step);
    let snapshot = rig.table.as_ref().unwrap().inner.load().unwrap();
    assert_eq!(snapshot.records.len(), 3);
    let shown = format!("{:?}", snapshot.records);
    assert!(!shown.contains("ana"), "{shown}");
    for record in &snapshot.records {
        assert_eq!(record.account(), None, "nobody's account");
    }
}

const NAMES: &[u8] = b"the key names are digested under, thirty-two";

#[test]
fn a_weak_key_is_refused_for_marks_and_for_names() {
    let short = [7u8; LEAST_KEY_BYTES - 1];
    let lasts = Duration::from_secs(60);
    assert!(matches!(
        Devices::new(&short, lasts),
        Err(SealError::WeakKey { least: 32 })
    ));
    assert!(matches!(
        Throttle::new(limits()).keyed(&short),
        Err(SealError::WeakKey { least: 32 })
    ));
    assert!(Devices::new(&[7u8; LEAST_KEY_BYTES], lasts).is_ok());
    assert!(Throttle::new(limits()).keyed(NAMES).is_ok());
}

#[test]
fn a_keyed_throttle_keeps_keyed_digests_counts_with_its_peers_and_knows_a_device() {
    let table = Arc::new(Local::default());
    let process = || {
        Throttle::new(limits())
            .shared(table.clone())
            .keyed(NAMES)
            .unwrap()
    };
    let keyed = process();
    let origin = Origin::new("10.0.0.9".parse().ok());
    let _ = keyed.begin(origin, ANA).unwrap();
    let kept = format!("{:?}", table.load().unwrap().records);
    assert!(kept.contains(&digest(Some(NAMES), "ana")), "{kept}");
    assert!(
        !kept.contains(&digest(None, "ana")),
        "a plain digest is guessed from a stolen table"
    );
    assert!(!format!("{keyed:?}").contains("the key names"));
    // Another process with the same key counts the same account.
    let other = process();
    for _ in 0..4 {
        let _ = other.begin(origin, Subject::Account(" Ana ")).unwrap();
    }
    assert_eq!(other.begin(origin, ANA).unwrap_err().limit, Limit::Account);
    // A device marked for the account is known to a keyed throttle: its own budget.
    let devices = Devices::new(
        b"a key the host keeps for its device marks",
        Duration::from_secs(3_600),
    )
    .unwrap();
    let mark = devices.mark("ana", 1, START);
    let device = devices.known(&mark, "ana", 1, START).unwrap();
    let attempt = keyed
        .begin(origin.device(&device), ANA)
        .expect("the owner's device is known when the throttle is keyed");
    keyed.succeeded(attempt);
}

#[test]
fn a_refusal_says_when_its_limit_lets_a_try_through_again() {
    let clears = |refused: Refused| i64::try_from(refused.clears_in.as_secs()).unwrap();
    for counts in BOTH {
        // One address at one account: the first of its five tries leaves first.
        let rig = rig(counts, limits());
        for n in 0..5 {
            rig.at(START + n * 60);
            let _ = rig.try_from(Some("10.0.0.9"), ANA).unwrap();
        }
        rig.at(START + 780);
        let refused = rig.try_from(Some("10.0.0.9"), ANA).unwrap_err();
        assert_eq!((refused.limit, clears(refused)), (Limit::Account, 120));
        rig.at(START + 899);
        assert_eq!(
            clears(rig.try_from(Some("10.0.0.9"), ANA).unwrap_err()),
            1,
            "{counts:?}"
        );
        rig.at(START + 900);
        assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 10), 1);
        let refused = rig.try_from(Some("10.0.0.9"), ANA).unwrap_err();
        assert_eq!(clears(refused), 60, "the next of them");
    }
    for counts in BOTH {
        // Both limits of a person's steps reached: the later of the two is when a step passes.
        let rig = rig(counts, limits());
        for n in 0..4 {
            rig.at(START + n * 900);
            for _ in 0..5 {
                let _ = rig.throttle.begin_step("id-ana").unwrap();
            }
        }
        let refused = rig.throttle.begin_step("id-ana").unwrap_err();
        assert_eq!(refused.limit, Limit::Person);
        let wait = clears(refused);
        assert_eq!(wait, 86_400 - 2_700, "{counts:?}");
        rig.at(START + 2_700 + wait - 1);
        assert_eq!(clears(rig.throttle.begin_step("id-ana").unwrap_err()), 1);
        rig.at(START + 2_700 + wait);
        assert!(rig.throttle.begin_step("id-ana").is_ok());
    }
    let mut none = limits();
    none.per_address = 0;
    let refused = rig(Counts::Process, none)
        .try_from(Some("10.0.0.9"), ANA)
        .unwrap_err();
    assert_eq!((refused.limit, clears(refused)), (Limit::Address, 900));
}

#[test]
fn an_unlocked_account_is_let_in_from_everywhere_and_no_other_budget_grows() {
    let ben = Subject::Account("ben");
    let devices = Devices::new(NAMES, Duration::from_secs(86_400)).unwrap();
    let mark = devices.mark("ana", 1, START);
    let device = devices.known(&mark, "ana", 1, START).unwrap();
    for counts in BOTH {
        for keyed in [false, true] {
            let mut rig = rig(counts, limits());
            if keyed {
                rig.throttle = rig.throttle.keyed(NAMES).unwrap();
            }
            let at_device = |rig: &Rig| {
                let origin = Origin::new("10.0.0.1".parse().ok()).device(&device);
                (0..10)
                    .take_while(|_| rig.throttle.begin(origin, ANA).is_ok())
                    .count()
            };
            assert_eq!(at_device(&rig), 5);
            assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 10), 5);
            assert_eq!(rig.failures(None, ANA, 10), 5);
            assert_eq!(rig.failures(Some("10.0.0.8"), ben, 10), 5);
            for n in 0..90 {
                let _ = rig.try_from(Some(&format!("192.0.2.{n}")), ANA).unwrap();
            }
            assert_eq!(rig.refusal(Some("10.0.0.7"), ANA), Limit::AccountAll);

            rig.throttle.clear_account(" ANA ").unwrap();
            let attempt = rig.try_from(Some("10.0.0.7"), ANA).unwrap();
            assert_eq!(attempt.wait, Duration::ZERO, "not slowed either");
            rig.throttle.succeeded(attempt);
            assert_eq!(at_device(&rig), 5, "{counts:?} keyed {keyed}");
            assert_eq!(rig.failures(None, ANA, 10), 5);
            assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 10), 5);
            // The address has failed ten times in all, at whichever account.
            assert_eq!(rig.refusal(Some("10.0.0.9"), ben), Limit::Address);
            assert_eq!(rig.refusal(Some("10.0.0.8"), ben), Limit::Account);
        }
    }
}

#[test]
fn an_unlock_the_table_did_not_take_is_an_error() {
    let rig = rig(Counts::Shared, limits());
    rig.table
        .as_ref()
        .unwrap()
        .down
        .store(true, Ordering::SeqCst);
    assert!(rig.throttle.clear_account("ana").is_err());
    assert!(rig.throttle.clear_person("id-ana").is_err());
}

/// The limit of a refusal and whether it counted the visitor's own tries alone.
fn whose(refused: Refused) -> (Limit, bool) {
    let told = refused.own_tries.then_some(refused.clears_in);
    assert_eq!(refused.tell_in(), told, "{refused:?}");
    (refused.limit, refused.own_tries)
}

#[test]
fn a_refusal_of_begin_says_whether_only_the_visitors_tries_were_counted() {
    let devices = Devices::new(NAMES, Duration::from_secs(3_600)).unwrap();
    let mark = devices.mark("ana", 1, START);
    let device = devices.known(&mark, "ana", 1, START).unwrap();
    for counts in BOTH {
        let rig = rig(counts, limits());
        let refusal = |address, who| whose(rig.try_from(address, who).expect_err("refused"));

        // The address's own record, at one account and at any.
        assert_eq!(rig.failures(Some("10.0.0.9"), ANA, 100), 5);
        assert_eq!(
            refusal(Some("10.0.0.9"), ANA),
            (Limit::Account, true),
            "{counts:?}"
        );
        assert_eq!(
            rig.failures(Some("10.0.0.9"), Subject::Certificate, 100),
            10
        );
        assert_eq!(
            refusal(Some("10.0.0.9"), Subject::Certificate),
            (Limit::Address, true)
        );

        // The record every visitor of unknown address shares, under either limit.
        assert_eq!(rig.failures(None, ANA, 100), 5);
        assert_eq!(refusal(None, ANA), (Limit::Account, false), "{counts:?}");
        assert_eq!(rig.failures(None, Subject::Certificate, 200), 100);
        assert_eq!(refusal(None, Subject::Certificate), (Limit::Unknown, false));

        // A /48, which many addresses share.
        for net in 0..5 {
            let address = format!("2001:db8:0:{net}::1");
            assert_eq!(rig.failures(Some(&address), Subject::Passkey, 100), 10);
        }
        assert_eq!(
            refusal(Some("2001:db8:0:5::1"), Subject::Passkey),
            (Limit::Network, false)
        );

        // An account from everywhere.
        let ben = Subject::Account("ben");
        for n in 0..100 {
            let _ = rig.try_from(Some(&format!("192.0.2.{n}")), ben).unwrap();
        }
        assert_eq!(
            refusal(Some("198.51.100.1"), ben),
            (Limit::AccountAll, false),
            "{counts:?}"
        );

        // A known device's own record.
        let origin = Origin::new(None).device(&device);
        for _ in 0..5 {
            let _ = rig.throttle.begin(origin, ANA).unwrap();
        }
        assert_eq!(
            whose(rig.throttle.begin(origin, ANA).unwrap_err()),
            (Limit::Device, true)
        );
    }
}

#[test]
fn a_try_refused_for_being_held_counted_nobody() {
    for counts in BOTH {
        let mut slow = limits();
        slow.slow_after = 0;
        slow.held_most = 0;
        let rig = rig(counts, slow);
        for address in [Some("10.0.0.1"), None] {
            assert_eq!(
                whose(rig.try_from(address, ANA).unwrap_err()),
                (Limit::Held, true),
                "{counts:?}"
            );
        }
    }
}

#[test]
fn a_refusal_on_the_overflow_record_is_not_the_visitors_alone() {
    for counts in BOTH {
        let mut few = limits();
        few.records_most = 20;
        let rig = rig(counts, few);
        for n in 0..20 {
            let address = format!("10.0.0.{n}");
            assert_eq!(
                rig.failures(Some(&address), Subject::Certificate, 100),
                10,
                "{counts:?}"
            );
        }
        let refusal = |address, who| whose(rig.try_from(Some(address), who).expect_err("refused"));
        // One stranger's five tries refuse another, who made none.
        assert_eq!(rig.failures(Some("10.0.1.1"), ANA, 100), 5);
        assert_eq!(
            refusal("10.0.1.2", ANA),
            (Limit::Account, false),
            "{counts:?}"
        );
        assert_eq!(
            rig.failures(Some("10.0.1.1"), Subject::Certificate, 200),
            100
        );
        assert_eq!(
            refusal("10.0.1.2", Subject::Certificate),
            (Limit::Unknown, false)
        );
        // An address that has a record of its own still has it.
        assert_eq!(
            refusal("10.0.0.0", Subject::Certificate),
            (Limit::Address, true)
        );
    }
}

#[test]
fn a_persons_later_steps_are_counted_from_anywhere() {
    for counts in BOTH {
        let rig = rig(counts, limits());
        for n in 0..4 {
            rig.at(START + n * 900);
            for _ in 0..5 {
                let _ = rig.throttle.begin_step("id-ana").unwrap();
            }
            if n == 0 {
                assert_eq!(
                    whose(rig.throttle.begin_step("id-ana").unwrap_err()),
                    (Limit::Person, false),
                    "{counts:?}"
                );
            }
        }
        rig.at(START + 3_600);
        assert_eq!(
            whose(rig.throttle.begin_step("id-ana").unwrap_err()),
            (Limit::PersonDay, false),
            "{counts:?}"
        );
    }
}

#[test]
fn a_typed_codes_address_record_is_the_addresss_own_and_its_persons_is_not() {
    let address = "10.0.0.9".parse().ok();
    for counts in BOTH {
        let rig = rig(counts, limits());
        let refusal =
            |person, from| whose(rig.throttle.begin_code(person, from).expect_err("refused"));
        for person in ["id-ana", "id-ben"] {
            for _ in 0..5 {
                let _ = rig.throttle.begin_code(person, address).unwrap();
            }
        }
        assert_eq!(
            refusal("id-ana", address),
            (Limit::Person, false),
            "{counts:?}"
        );
        assert_eq!(refusal("id-cy", address), (Limit::Address, true));
    }
}
