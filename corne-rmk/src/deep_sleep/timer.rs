//! Kiedy zasnąć: logika bez sprzętu, testowalna na komputerze:
//! `rustc --test --edition 2021 src/deep_sleep/timer.rs -o /tmp/timer && /tmp/timer`
//!
//! Czas w milisekundach od startu.

/// Krótkie czasy do sprawdzenia na klawiaturze: `CORNE_SLEEP_TEST=1` przy kompilacji.
const TEST: bool = match option_env!("CORNE_SLEEP_TEST") {
    Some(value) => matches!(value.as_bytes(), b"1"),
    None => false,
};

const IDLE: u64 = if TEST { 60_000 } else { 30 * 60_000 };
const LONELY: u64 = if TEST { 20_000 } else { 2 * 60_000 };
/// Tyle czekamy na puszczenie klawiszy, potem rezygnujemy.
const RELEASE_LIMIT: u64 = 10_000;
/// Tyle klawisze muszą być stale puszczone (drgania styków).
const RELEASE_STABLE: u64 = 50;
const RELEASE_POLL: u64 = 20;
/// Pauza na dokończenie zapisów do flasha.
const SETTLE: u64 = 1_000;
/// Jak często sprawdzać USB, żeby po odłączeniu liczyć pełny czas od nowa.
const USB_POLL: u64 = 1_000;

#[derive(Clone, Copy)]
pub struct Timeouts {
    /// Bez zdarzeń klawiszy.
    idle: u64,
    /// Bez łączności z lewą połówką i bez klawiszy; `None` po lewej.
    lonely: Option<u64>,
}

pub const CENTRAL: Timeouts = Timeouts {
    idle: IDLE,
    lonely: None,
};

pub const PERIPHERAL: Timeouts = Timeouts {
    idle: IDLE,
    lonely: Some(LONELY),
};

#[derive(Clone, Copy)]
enum Phase {
    Awake,
    /// Czekanie na puszczenie wszystkich klawiszy. `manual`: na życzenie (User8).
    Releasing {
        since: u64,
        released_since: Option<u64>,
        manual: bool,
    },
    Settling {
        until: u64,
        manual: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Wywołać `poll` ponownie o tej chwili (albo po zdarzeniu).
    Wait(u64),
    PowerOff,
}

pub struct Sleeper {
    timeouts: Timeouts,
    last_key: u64,
    /// Od kiedy nie ma łączności ani klawiszy.
    lonely_since: Option<u64>,
    phase: Phase,
}

impl Sleeper {
    /// Po starcie prawa połówka nie ma jeszcze łączności.
    pub fn new(timeouts: Timeouts, now: u64) -> Self {
        Self {
            timeouts,
            last_key: now,
            lonely_since: timeouts.lonely.map(|_| now),
            phase: Phase::Awake,
        }
    }

    /// Dowolne zdarzenie klawisza. Przerywa usypianie automatyczne.
    pub fn key(&mut self, now: u64) {
        self.restart(now);
    }

    /// Powtórzone `false` (każda próba rozgłaszania) nie zaczyna liczenia od nowa.
    pub fn link(&mut self, now: u64, connected: bool) {
        if self.timeouts.lonely.is_none() {
            return;
        }
        if connected {
            self.lonely_since = None;
        } else if self.lonely_since.is_none() {
            self.lonely_since = Some(now);
        }
    }

    pub fn sleep_now(&mut self, now: u64) {
        self.release(now, true);
    }

    /// `keys_down` jest pytane tylko w trakcie usypiania.
    pub fn poll(&mut self, now: u64, usb: bool, keys_down: impl FnOnce() -> bool) -> Step {
        if usb {
            self.restart(now);
        }
        match self.phase {
            Phase::Awake => {
                if !usb && self.due(now) {
                    self.release(now, false);
                    Step::Wait(now)
                } else {
                    Step::Wait(self.next_due().min(now + USB_POLL))
                }
            }
            // Klawisz, łączność albo USB w trakcie usypiania automatycznego.
            Phase::Releasing { manual: false, .. } | Phase::Settling { manual: false, .. } if !self.due(now) => {
                self.phase = Phase::Awake;
                Step::Wait(now)
            }
            Phase::Releasing {
                since,
                released_since,
                manual,
            } => {
                if keys_down() {
                    if now - since >= RELEASE_LIMIT {
                        self.phase = Phase::Awake;
                        self.restart(now);
                    } else {
                        self.release(since, manual);
                    }
                } else {
                    let released = released_since.unwrap_or(now);
                    self.phase = if now - released >= RELEASE_STABLE {
                        Phase::Settling {
                            until: now + SETTLE,
                            manual,
                        }
                    } else {
                        Phase::Releasing {
                            since,
                            released_since: Some(released),
                            manual,
                        }
                    };
                }
                Step::Wait(now + RELEASE_POLL)
            }
            Phase::Settling { until, manual } => {
                if now < until {
                    Step::Wait(until)
                } else if keys_down() {
                    self.release(now, manual);
                    Step::Wait(now + RELEASE_POLL)
                } else {
                    Step::PowerOff
                }
            }
        }
    }

    /// Po `PowerOff` układ jednak nie zasnął, bo w ostatniej chwili wciśnięto klawisz.
    pub fn entry_failed(&mut self, now: u64) {
        if let Phase::Settling { manual: true, .. } = self.phase {
            self.release(now, true);
        } else {
            self.phase = Phase::Awake;
            self.restart(now);
        }
    }

    fn release(&mut self, since: u64, manual: bool) {
        self.phase = Phase::Releasing {
            since,
            released_since: None,
            manual,
        };
    }

    fn restart(&mut self, now: u64) {
        self.last_key = now;
        self.lonely_since = self.lonely_since.map(|_| now);
    }

    fn next_due(&self) -> u64 {
        let idle = self.last_key + self.timeouts.idle;
        match (self.lonely_since, self.timeouts.lonely) {
            (Some(since), Some(lonely)) => idle.min(since + lonely),
            _ => idle,
        }
    }

    fn due(&self, now: u64) -> bool {
        now >= self.next_due()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wywołuje `poll` jak procesor, aż do `end` albo uśpienia; zwraca chwilę uśpienia.
    fn run(s: &mut Sleeper, from: u64, end: u64, usb: bool, down: bool) -> Option<u64> {
        let mut now = from;
        while now <= end {
            match s.poll(now, usb, || down) {
                Step::PowerOff => return Some(now),
                Step::Wait(next) => now = next.max(now + 1),
            }
        }
        None
    }

    /// Od upływu czasu do wyłączenia: stabilne puszczenie i pauza na flash.
    fn entered(due: u64, off: Option<u64>) -> bool {
        off.is_some_and(|off| (due + SETTLE..due + SETTLE + 200).contains(&off))
    }

    #[test]
    fn timeouts_match_variant() {
        let expected = if TEST { (60_000, 20_000) } else { (1_800_000, 120_000) };
        assert_eq!((CENTRAL.idle, PERIPHERAL.lonely), (expected.0, Some(expected.1)));
        assert_eq!((CENTRAL.lonely, PERIPHERAL.idle), (None, expected.0));
    }

    #[test]
    fn idle_and_key_reset() {
        let mut s = Sleeper::new(CENTRAL, 0);
        assert!(entered(IDLE, run(&mut s, 0, 2 * IDLE, false, false)));
        let mut s = Sleeper::new(CENTRAL, 0);
        assert_eq!(run(&mut s, 0, IDLE - 1, false, false), None);
        s.key(IDLE - 1);
        assert!(entered(2 * IDLE - 1, run(&mut s, IDLE - 1, 3 * IDLE, false, false)));
    }

    #[test]
    fn usb_blocks_and_unplug_counts_from_zero() {
        for timeouts in [CENTRAL, PERIPHERAL] {
            let mut s = Sleeper::new(timeouts, 0);
            assert_eq!(run(&mut s, 0, 2 * IDLE, true, false), None);
            let wait = timeouts.lonely.unwrap_or(timeouts.idle);
            let off = run(&mut s, 2 * IDLE + 1, 4 * IDLE, false, false).unwrap();
            assert!(off >= 2 * IDLE + wait - USB_POLL && off < 2 * IDLE + wait + SETTLE + 1_000);
        }
    }

    #[test]
    fn lonely_from_boot_ignores_repeated_disconnect() {
        let mut s = Sleeper::new(PERIPHERAL, 0);
        assert_eq!(run(&mut s, 0, LONELY / 2, false, false), None);
        s.link(LONELY / 2, false);
        assert!(entered(LONELY, run(&mut s, LONELY / 2, 2 * IDLE, false, false)));
    }

    #[test]
    fn link_cancels_lonely_and_loss_restarts_it() {
        let mut s = Sleeper::new(PERIPHERAL, 0);
        s.link(10, true);
        assert_eq!(run(&mut s, 10, IDLE - 1, false, false), None);
        let mut s = Sleeper::new(PERIPHERAL, 0);
        s.link(10, true);
        s.link(1_000, false);
        assert!(entered(1_000 + LONELY, run(&mut s, 1_000, 2 * IDLE, false, false)));
    }

    #[test]
    fn own_key_restarts_lonely() {
        let mut s = Sleeper::new(PERIPHERAL, 0);
        s.key(LONELY - 1);
        assert!(entered(2 * LONELY - 1, run(&mut s, LONELY - 1, 2 * IDLE, false, false)));
    }

    #[test]
    fn connected_peripheral_sleeps_when_idle() {
        let mut s = Sleeper::new(PERIPHERAL, 0);
        s.link(0, true);
        assert!(entered(IDLE, run(&mut s, 0, 2 * IDLE, false, false)));
    }

    #[test]
    fn sleep_now_works_on_usb_and_survives_key_events() {
        let mut s = Sleeper::new(CENTRAL, 0);
        s.sleep_now(100);
        assert_eq!(run(&mut s, 100, 500, true, true), None);
        s.key(500);
        assert!(entered(500, run(&mut s, 501, 5_000, true, false)));
    }

    #[test]
    fn stuck_key_gives_up_and_restarts() {
        let mut s = Sleeper::new(CENTRAL, 0);
        s.sleep_now(0);
        assert_eq!(run(&mut s, 0, RELEASE_LIMIT + 100, false, true), None);
        // Po rezygnacji zwykłe liczenie od nowa.
        assert_eq!(run(&mut s, RELEASE_LIMIT + 100, IDLE, false, false), None);

        let mut s = Sleeper::new(CENTRAL, 0);
        assert_eq!(run(&mut s, 0, IDLE + RELEASE_LIMIT + 100, false, true), None);
        let again = 2 * IDLE + RELEASE_LIMIT;
        let off = run(&mut s, IDLE + RELEASE_LIMIT + 100, 3 * IDLE, false, false);
        assert!(off.is_some_and(|off| off >= again && off < again + SETTLE + 200));
    }

    #[test]
    fn key_aborts_automatic_sleep_during_pause() {
        let mut s = Sleeper::new(CENTRAL, 0);
        assert_eq!(run(&mut s, 0, IDLE + 500, false, false), None);
        s.key(IDLE + 500);
        assert_eq!(run(&mut s, IDLE + 501, 2 * IDLE, false, false), None);
    }

    #[test]
    fn usb_and_link_abort_automatic_sleep() {
        let mut s = Sleeper::new(CENTRAL, 0);
        assert_eq!(run(&mut s, 0, IDLE + 500, false, false), None);
        assert_eq!(run(&mut s, IDLE + 501, IDLE + 3_000, true, false), None);

        let mut s = Sleeper::new(PERIPHERAL, 0);
        assert_eq!(run(&mut s, 0, LONELY + 500, false, false), None);
        s.link(LONELY + 500, true);
        assert_eq!(run(&mut s, LONELY + 501, LONELY + 3_000, false, false), None);
    }

    #[test]
    fn failed_entry() {
        let mut s = Sleeper::new(CENTRAL, 0);
        s.sleep_now(0);
        let off = run(&mut s, 0, 5_000, false, false).unwrap();
        s.entry_failed(off);
        assert!(run(&mut s, off, off + 5_000, false, false).is_some());

        let mut s = Sleeper::new(CENTRAL, 0);
        let off = run(&mut s, 0, 2 * IDLE, false, false).unwrap();
        s.entry_failed(off);
        assert_eq!(run(&mut s, off, off + IDLE - 1, false, false), None);
    }
}
