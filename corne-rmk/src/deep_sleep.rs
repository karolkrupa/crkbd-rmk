//! Deep sleep (System OFF), wspólny dla obu połówek. Czasy i przebieg: `deep_sleep/timer.rs`.
//!
//! Budzi klawisz danej połówki (wiersz w stan wysoki), a wybudzenie to restart. Skrajna
//! zewnętrzna kolumna nie budzi: jest w niej klawisz bootmagic, który trzymany przy starcie
//! uruchomiłby bootloader.

mod timer;

use cortex_m::asm;
use embassy_nrf::pac;
use embassy_nrf::pac::gpio::{regs, vals, Gpio};
use embassy_time::{Instant, Timer};
use rmk::core_traits::Runnable;
use rmk::embassy_futures::select::{select, Either};
use rmk::event::{ActionEvent, CentralConnectedEvent, EventSubscriber, KeyboardEvent, SubscribableEvent};
use rmk::futures::{select_biased, FutureExt};
use rmk::processor::Processor;
use rmk::types::action::Action;
use timer::{Sleeper, Step};

/// Klawisz "uśpij teraz". Przy 3 profilach BLE i bez `dongle` RMK nic z nim nie robi.
const SLEEP_KEY: u8 = 8;

/// Port i numer pinu.
#[derive(Clone, Copy)]
struct Pin(u8, usize);

// Jak w keyboard.toml. Obie połówki używają tych samych pinów, prawa ma kolumny w odwrotnej
// kolejności, więc skrajna zewnętrzna kolumna to po obu stronach P0.31.
const ROWS: [Pin; 4] = [Pin(0, 22), Pin(0, 24), Pin(1, 0), Pin(0, 11)];
const COLS: [Pin; 6] = [Pin(0, 31), Pin(0, 29), Pin(0, 2), Pin(1, 15), Pin(1, 13), Pin(1, 11)];
const BOOTMAGIC_COL: Pin = Pin(0, 31);

/// Szyna VCC (LED-y i OLED), linia danych RGB, I2C OLED-a.
const RAIL: Pin = Pin(0, 13);
const RGB_DATA: Pin = Pin(0, 6);
const I2C: [Pin; 2] = [Pin(0, 17), Pin(0, 20)];

/// Cykle przy 64 MHz.
const SETTLE_SHORT: u32 = 640; // 10 us
const SETTLE_WAKE: u32 = 64_000; // 1 ms

#[derive(Clone, Copy)]
pub enum Event {
    Key,
    Action(ActionEvent),
    Link(CentralConnectedEvent),
}

/// Kanał `ActionEvent` i `KeyboardEvent` wstrzymuje nadawcę, gdy subskrybent nie czyta,
/// więc pętla niżej nigdzie nie czeka poza `select`.
pub struct Events {
    key: <KeyboardEvent as SubscribableEvent>::Subscriber,
    /// Tylko lewa.
    action: Option<<ActionEvent as SubscribableEvent>::Subscriber>,
    /// Tylko prawa.
    link: Option<<CentralConnectedEvent as SubscribableEvent>::Subscriber>,
}

impl Events {
    fn new(central: bool) -> Self {
        Self {
            key: KeyboardEvent::subscriber(),
            action: central.then(ActionEvent::subscriber),
            link: (!central).then(CentralConnectedEvent::subscriber),
        }
    }
}

async fn optional<S: EventSubscriber>(subscriber: &mut Option<S>) -> S::Event {
    match subscriber {
        Some(subscriber) => subscriber.next_event().await,
        None => core::future::pending().await,
    }
}

impl EventSubscriber for Events {
    type Event = Event;

    async fn next_event(&mut self) -> Event {
        select_biased! {
            _ = self.key.next_event().fuse() => Event::Key,
            e = optional(&mut self.action).fuse() => Event::Action(e),
            e = optional(&mut self.link).fuse() => Event::Link(e),
        }
    }
}

pub struct DeepSleep {
    central: bool,
    events: Events,
    sleeper: Sleeper,
}

impl DeepSleep {
    // Każdy bin używa tylko jednego z konstruktorów.
    #[allow(dead_code)]
    pub fn central() -> Self {
        Self::new(true, timer::CENTRAL)
    }

    #[allow(dead_code)]
    pub fn peripheral() -> Self {
        Self::new(false, timer::PERIPHERAL)
    }

    fn new(central: bool, timeouts: timer::Timeouts) -> Self {
        Self {
            central,
            events: Events::new(central),
            sleeper: Sleeper::new(timeouts, now()),
        }
    }
}

fn now() -> u64 {
    Instant::now().as_millis()
}

impl Processor for DeepSleep {
    type Event = Event;

    /// Wymagane przez trait, nieużywane: `process_loop` czyta `self.events`.
    fn subscriber() -> impl EventSubscriber<Event = Event> {
        Events::new(true)
    }

    async fn process(&mut self, event: Event) {
        match event {
            Event::Key => self.sleeper.key(now()),
            Event::Action(event) => {
                if event.action == Action::User(SLEEP_KEY) && event.keyboard_event.pressed {
                    self.sleeper.sleep_now(now());
                }
            }
            Event::Link(event) => self.sleeper.link(now(), event.connected),
        }
    }

    async fn process_loop(&mut self) -> ! {
        loop {
            let usb = pac::POWER.usbregstatus().read().vbusdetect();
            match self.sleeper.poll(now(), usb, keys_down) {
                Step::Wait(until) => {
                    let next = select(self.events.next_event(), Timer::at(Instant::from_millis(until + 1))).await;
                    if let Either::First(event) = next {
                        self.process(event).await;
                    }
                }
                Step::PowerOff => {
                    power_off(self.central);
                    // Wraca tylko, gdy w ostatniej chwili wciśnięto klawisz.
                    self.sleeper.entry_failed(now());
                }
            }
        }
    }
}

impl Runnable for DeepSleep {
    async fn run(&mut self) -> ! {
        self.process_loop().await
    }
}

fn port(pin: Pin) -> Gpio {
    if pin.0 == 0 {
        pac::P0
    } else {
        pac::P1
    }
}

fn drive(pin: Pin, high: bool) {
    if high {
        port(pin).outset().write(|w| w.set_pin(pin.1, true));
    } else {
        port(pin).outclr().write(|w| w.set_pin(pin.1, true));
    }
}

fn any_row_high() -> bool {
    ROWS.iter().any(|&row| port(row).in_().read().pin(row.1))
}

/// Czy którykolwiek klawisz jest wciśnięty. Matryca RMK steruje kolumnami po swojemu, więc na
/// chwilę ustawiamy wszystkie wysoko i przywracamy poprzedni stan.
fn keys_down() -> bool {
    critical_section::with(|_| {
        let previous = COLS.map(|col| port(col).out().read().pin(col.1));
        COLS.iter().for_each(|&col| drive(col, true));
        asm::delay(SETTLE_SHORT);
        let down = any_row_high();
        COLS.iter().zip(previous).for_each(|(&col, high)| drive(col, high));
        down
    })
}

/// Stan GPIO sprzed przygotowania wybudzania, na wypadek rezygnacji.
struct Saved {
    out: [u32; 2],
    p0: [regs::PinCnf; 32],
    p1: [regs::PinCnf; 16],
}

impl Saved {
    fn take() -> Self {
        Self {
            out: [pac::P0.out().read().0, pac::P1.out().read().0],
            p0: core::array::from_fn(|n| pac::P0.pin_cnf(n).read()),
            p1: core::array::from_fn(|n| pac::P1.pin_cnf(n).read()),
        }
    }

    fn restore(&self) {
        pac::P0.out().write_value(regs::Out(self.out[0]));
        pac::P1.out().write_value(regs::Out(self.out[1]));
        for (n, &cnf) in self.p0.iter().enumerate() {
            pac::P0.pin_cnf(n).write_value(cnf);
        }
        for (n, &cnf) in self.p1.iter().enumerate() {
            pac::P1.pin_cnf(n).write_value(cnf);
        }
    }
}

fn output(pin: Pin, high: bool) {
    drive(pin, high);
    port(pin).pin_cnf(pin.1).write(|w| {
        w.set_dir(vals::Dir::Output);
        w.set_input(vals::Input::Disconnect);
    });
}

/// Wiersze budzą stanem wysokim, kolumny (poza bootmagic) zostają wysoko. Stan GPIO trwa
/// w System OFF.
fn configure_wake() {
    // Żaden inny pin nie może mieć SENSE (RMK używa go do budzenia skanowania).
    for (gpio, pins) in [(pac::P0, 32), (pac::P1, 16)] {
        for n in 0..pins {
            gpio.pin_cnf(n).modify(|w| w.set_sense(vals::Sense::Disabled));
        }
    }
    for col in COLS {
        output(col, true);
    }
    drive(BOOTMAGIC_COL, false);
    for row in ROWS {
        port(row).pin_cnf(row.1).write(|w| {
            w.set_dir(vals::Dir::Input);
            w.set_input(vals::Input::Connect);
            w.set_pull(vals::Pull::Pulldown);
            w.set_sense(vals::Sense::High);
        });
    }
    pac::P0.latch().write_value(regs::Latch(u32::MAX));
    pac::P1.latch().write_value(regs::Latch(u32::MAX));
}

/// Odcina zasilanie OLED-a i LED-ów; SDA/SCL nie mogą zasilać wyświetlacza.
fn power_down_peripherals(central: bool) {
    if central {
        // Transfer do OLED-a mógł być w toku, a przed System OFF EasyDMA musi skończyć.
        let twim = pac::TWIM0;
        if twim.enable().read().enable() != pac::twim::vals::Enable::Disabled {
            twim.events_stopped().write_value(0);
            twim.tasks_stop().write_value(1);
            for _ in 0..100_000 {
                if twim.events_stopped().read() != 0 {
                    break;
                }
            }
            twim.enable().write(|w| w.set_enable(pac::twim::vals::Enable::Disabled));
        }
        for pin in I2C {
            // Stan po resecie: wejście odłączone, bez podciągania.
            port(pin).pin_cnf(pin.1).write(|w| w.set_input(vals::Input::Disconnect));
        }
        output(RGB_DATA, false);
    }
    output(RAIL, false);
}

/// Bez `await` aż do System OFF. Wraca tylko, gdy wciśnięty jest klawisz.
fn power_off(central: bool) {
    critical_section::with(|_| {
        let saved = Saved::take();

        // Najpierw z kolumną bootmagic wysoko, żeby zauważyć też jej klawisze.
        COLS.iter().for_each(|&col| drive(col, true));
        asm::delay(SETTLE_SHORT);
        if any_row_high() {
            saved.restore();
            return;
        }
        configure_wake();
        asm::delay(SETTLE_WAKE);
        if any_row_high() {
            saved.restore();
            return;
        }

        // Stąd nie ma powrotu: także przerwania MPSL nie mogą już nic zacząć.
        cortex_m::interrupt::disable();
        power_down_peripherals(central);
        pac::POWER.systemoff().write(|w| w.set_systemoff(true));
        asm::dsb();
        // Pod debuggerem System OFF jest tylko emulowany i procesor działa dalej: czekamy
        // tu na reset (klawisz budzący też go wywoła).
        loop {
            asm::wfe();
        }
    })
}
