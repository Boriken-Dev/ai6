use std::collections::HashSet;
use std::sync::Barrier;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::thread;

use coqui_builder::Partial;

use super::*;
use crate::MemoryTable;

/// Pairings whose codes are the digits of what `code` answers for the draw's number, and their
/// clock.
fn drawing(code: fn(usize) -> usize) -> (Pairings, Arc<AtomicI64>) {
    let now = Arc::new(AtomicI64::new(1_700_000_000));
    let clock = now.clone();
    let limits = PairingLimits::default().code_length(4);
    let mut pairings = Pairings::new(Arc::new(MemoryTable::new()), limits)
        .unwrap()
        .clock(move || clock.load(Ordering::SeqCst));
    let draws = AtomicUsize::new(0);
    pairings.draw =
        Arc::new(move |_| Ok(format!("{:04}", code(draws.fetch_add(1, Ordering::SeqCst)))));
    (pairings, now)
}

fn asking(pairings: &Pairings) -> Asking {
    let device = About {
        name: "television",
        address: None,
    };
    pairings.ask(device).unwrap()
}

fn drawn(pairings: &Pairings) -> String {
    match asking(pairings) {
        Asking::Asked(asked) => asked.code.unwrap().as_str().to_owned(),
        full @ Asking::Full { .. } => panic!("expected a request, got {full:?}"),
    }
}

#[test]
fn a_code_is_drawn_again_when_taken() {
    let (pairings, _) = drawing(|draw| if draw < 3 { 1 } else { 2 });
    assert_eq!(drawn(&pairings), "0001");
    assert_eq!(drawn(&pairings), "0002");
}

#[test]
fn no_code_left_to_draw_is_full_until_one_ends() {
    let (pairings, now) = drawing(|_| 1);
    assert_eq!(drawn(&pairings), "0001");
    let full = Asking::Full {
        again_in: Duration::from_secs(300),
    };
    assert_eq!(asking(&pairings), full);
    now.fetch_add(300, Ordering::SeqCst);
    assert_eq!(drawn(&pairings), "0001");
}

#[test]
fn a_code_of_a_request_ahead_of_the_clock_is_not_drawn_again() {
    let (pairings, now) = drawing(|draw| if draw < 2 { 1 } else { 2 });
    assert_eq!(drawn(&pairings), "0001");
    now.fetch_add(-61, Ordering::SeqCst);
    assert_eq!(drawn(&pairings), "0002");
}

#[test]
fn requests_made_at_once_share_no_code() {
    // Every code is drawn four times over.
    let (pairings, _) = drawing(|draw| draw / 4);
    let start = Barrier::new(12);
    let codes: HashSet<String> = thread::scope(|scope| {
        let threads: Vec<_> = (0..12)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    drawn(&pairings)
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect()
    });
    assert_eq!(codes.len(), 12, "a code was handed out twice");
}

#[test]
fn pairing_limits_describe_defaults_and_keys() {
    let defaults = Partial::<PairingLimits>::new().build().unwrap();
    assert_eq!(defaults, PairingLimits::DEFAULT);
    assert_eq!(defaults.lasts_s, 300);
    assert_eq!(defaults.code_length, 6);
    assert_eq!(defaults.wrong_codes, 5);
    assert_eq!(defaults.wrong_codes_address, 50);
    assert_eq!(defaults.window_s, 900);
    assert_eq!(defaults.per_address, 16);
    assert_eq!(defaults.waiting_most, 10_000);
    assert_eq!(defaults.again_s, 3);
    assert_eq!(defaults.approvers, Approvers::Never);

    let mut custom = Partial::<PairingLimits>::new();
    custom.set("lasts_s", "600").unwrap();
    custom.set("approvers", "offered").unwrap();
    custom.set("wrong_codes_address", "7").unwrap();
    let built = custom.build().unwrap();
    assert_eq!(built.lasts_s, 600);
    assert_eq!(built.wrong_codes_address, 7);
    assert_eq!(built.approvers, Approvers::Offered);
}

#[test]
fn a_typed_code_reads_as_it_was_drawn() {
    assert_eq!(normal_code("abc123").as_deref(), Some("ABC123"));
    assert_eq!(normal_code(" aB c-12\u{2013}3 ").as_deref(), Some("ABC123"));
    assert_eq!(normal_code("iIlL-oO").as_deref(), Some("111100"));
    assert_eq!(normal_code("ABCU23"), None);
    assert_eq!(normal_code("ABC 12!"), None);
    assert_eq!(normal_code("\u{e9}BC123"), None);
    assert_eq!(normal_code(&"A".repeat(MAX_TEXT_BYTES + 1)), None);
}

#[test]
fn a_drawn_code_is_of_its_length_and_alphabet() {
    for length in [4, 6, 32] {
        let code = draw_code(length).unwrap();
        assert_eq!(code.len(), usize::try_from(length).unwrap());
        assert_eq!(normal_code(&code).as_deref(), Some(code.as_str()));
    }
}

#[test]
fn link_puts_the_code_in_the_fragment() {
    for (page, linked) in [
        ("https://host/pair", "https://host/pair#code=ABC123"),
        (
            "https://host/app/pair/",
            "https://host/app/pair/#code=ABC123",
        ),
        (
            "https://host/pair?lang=es",
            "https://host/pair?lang=es#code=ABC123",
        ),
        ("https://host/#/pair", "https://host/#/pair?code=ABC123"),
        (
            "https://host/#/pair?from=tv",
            "https://host/#/pair?from=tv&code=ABC123",
        ),
        ("https://host/pair#", "https://host/pair#code=ABC123"),
        ("https://host/#/pair?", "https://host/#/pair?code=ABC123"),
    ] {
        assert_eq!(link(page, "ABC123"), linked, "{page}");
        let offered = linked.replace("code=", "offer=");
        assert_eq!(offer_link(page, "ABC123"), offered, "{page}");
    }
}
