//! Lewy OLED: ekran stanu (baterie obu połówek i wyjście), oszczędny jak "glance" z ZMK.
//!
//! Widok świeci 4 s, potem ekran gaśnie i szyna VCC (P0.13) jest odcinana. Wraca po zmianie
//! stanu połączenia albo po pierwszym klawiszu po co najmniej 30 s ciszy.
//! Brak albo błąd wyświetlacza nie wpływa na klawiaturę.

mod view;

use embassy_nrf::gpio::{Level, Output as Pin, OutputDrive};
use embassy_nrf::interrupt::{self, InterruptExt, Priority};
use embassy_nrf::twim::{self, Twim};
use embassy_nrf::{bind_interrupts, peripherals, Peri};
use embassy_time::{with_timeout, Duration, Instant, Timer};
use rmk::core_traits::Runnable;
use rmk::embassy_futures::select::{select, Either};
use rmk::event::{
    BatteryStatusEvent, ConnectionStatusChangeEvent, EventSubscriber, KeyboardEvent, PeripheralBatteryEvent,
    PeripheralConnectedEvent, SubscribableEvent,
};
use rmk::futures::{select_biased, FutureExt};
use rmk::processor::Processor;
use rmk::types::battery::{BatteryStatus, ChargeState};
use rmk::types::ble::BleState;
use rmk::types::connection::ConnectionType;
use view::{Battery, Frame, Output, State};

bind_interrupts!(struct Irqs {
    TWISPI0 => twim::InterruptHandler<peripherals::TWISPI0>;
});

const ADDRESS: u8 = 0x3C;
const SHOW_TIME: Duration = Duration::from_secs(4);
/// Tyle bez zdarzeń klawiszy, żeby następne wciśnięcie zapaliło ekran.
const QUIET_BEFORE_SHOW: Duration = Duration::from_secs(30);
/// Czas od włączenia szyny VCC do pierwszej komendy.
const RAIL_SETTLE: Duration = Duration::from_millis(100);
/// Jak często przy włączonym ekranie sprawdzać obecność zasilania z USB.
const VBUS_POLL: Duration = Duration::from_secs(1);
/// Na jedną transakcję; strona (129 bajtów przy 400 kHz) trwa około 3 ms.
const I2C_TIMEOUT: Duration = Duration::from_millis(50);

const CONTRAST: u8 = 128;

#[derive(Clone)]
pub enum Event {
    Connection(ConnectionStatusChangeEvent),
    RightConnected(PeripheralConnectedEvent),
    RightBattery(PeripheralBatteryEvent),
    LeftBattery(BatteryStatusEvent),
    Key(KeyboardEvent),
}

/// Po jednym slocie subskrybenta na zdarzenie (limity `subs` w RMK są stałe).
pub struct Events {
    connection: <ConnectionStatusChangeEvent as SubscribableEvent>::Subscriber,
    right_connected: <PeripheralConnectedEvent as SubscribableEvent>::Subscriber,
    right_battery: <PeripheralBatteryEvent as SubscribableEvent>::Subscriber,
    left_battery: <BatteryStatusEvent as SubscribableEvent>::Subscriber,
    key: <KeyboardEvent as SubscribableEvent>::Subscriber,
}

impl Events {
    fn new() -> Self {
        Self {
            connection: ConnectionStatusChangeEvent::subscriber(),
            right_connected: PeripheralConnectedEvent::subscriber(),
            right_battery: PeripheralBatteryEvent::subscriber(),
            left_battery: BatteryStatusEvent::subscriber(),
            key: KeyboardEvent::subscriber(),
        }
    }
}

impl EventSubscriber for Events {
    type Event = Event;

    async fn next_event(&mut self) -> Event {
        select_biased! {
            e = self.connection.next_event().fuse() => Event::Connection(e),
            e = self.right_connected.next_event().fuse() => Event::RightConnected(e),
            e = self.right_battery.next_event().fuse() => Event::RightBattery(e),
            e = self.left_battery.next_event().fuse() => Event::LeftBattery(e),
            e = self.key.next_event().fuse() => Event::Key(e),
        }
    }
}

#[derive(Clone, Copy)]
enum Power {
    /// Szyna VCC odcięta, żadnego I2C.
    Off,
    /// Szyna włączona, czekamy do podanej chwili.
    Settling(Instant),
    On,
}

enum Panel {
    /// Do zainicjowania (po włączeniu szyny albo ponownej próbie).
    Uninitialized,
    Showing(Frame),
    /// Błąd I2C: bez dalszych prób do następnego zapalenia.
    Failed,
}

pub struct Glance {
    twim: Peri<'static, peripherals::TWISPI0>,
    sda: Peri<'static, peripherals::P0_17>,
    scl: Peri<'static, peripherals::P0_20>,
    rail: Pin<'static>,
    events: Events,
    state: State,
    /// Aktywne wyjście, profil i stan BLE; zmiana zapala ekran.
    link: (Option<ConnectionType>, u8, BleState),
    power: Power,
    panel: Panel,
    off_at: Instant,
    last_key: Instant,
}

impl Glance {
    /// Subskrybuje zdarzenia od razu, żeby nie zgubić pierwszych, i włącza szynę VCC.
    pub fn new(
        twim: Peri<'static, peripherals::TWISPI0>,
        sda: Peri<'static, peripherals::P0_17>,
        scl: Peri<'static, peripherals::P0_20>,
        rail: Peri<'static, peripherals::P0_13>,
    ) -> Self {
        // Priorytety 0, 1 i 4 należą do MPSL.
        interrupt::TWISPI0.set_priority(Priority::P3);
        let now = Instant::now();
        Self {
            twim,
            sda,
            scl,
            rail: Pin::new(rail, Level::High, OutputDrive::Standard),
            events: Events::new(),
            state: State {
                left: Battery::UNKNOWN,
                right: Battery::UNKNOWN,
                right_connected: false,
                output: Output::Bluetooth {
                    profile: 0,
                    connected: false,
                },
            },
            link: (None, 0, BleState::Inactive),
            power: Power::Settling(now + RAIL_SETTLE),
            panel: Panel::Uninitialized,
            off_at: now + SHOW_TIME,
            last_key: now,
        }
    }

    /// Zapala ekran na `SHOW_TIME`; przy zgaszonym najpierw włącza szynę VCC.
    fn show(&mut self) {
        let now = Instant::now();
        if matches!(self.power, Power::Off) {
            self.rail.set_high();
            self.power = Power::Settling(now + RAIL_SETTLE);
        }
        self.off_at = now + SHOW_TIME;
        if matches!(self.panel, Panel::Failed) {
            self.panel = Panel::Uninitialized;
        }
    }

    fn on_key(&mut self, pressed: bool) {
        let now = Instant::now();
        let quiet = now.duration_since(self.last_key) >= QUIET_BEFORE_SHOW;
        self.last_key = now;
        if pressed && quiet {
            self.show();
        }
    }

    /// Wykonuje zaległe przejścia i odświeża ekran, jeśli coś się zmieniło. Zwraca chwilę,
    /// dla której to policzono.
    async fn update(&mut self) -> Instant {
        let now = Instant::now();
        if let Power::Settling(ready) = self.power {
            if now >= ready {
                self.power = Power::On;
                // Czas świecenia liczony od chwili, gdy można coś pokazać.
                self.off_at = now + SHOW_TIME;
            }
        }
        if matches!(self.power, Power::On) {
            if now < self.off_at {
                self.draw().await;
            } else {
                if matches!(self.panel, Panel::Showing(_)) {
                    // Bez znaczenia, czy się uda: zaraz odcinamy zasilanie.
                    let _ = self.display_off().await;
                }
                self.rail.set_low();
                self.power = Power::Off;
                self.panel = Panel::Uninitialized;
            }
        }
        now
    }

    /// `drawn`: chwila z `update`. Termin, który minął w trakcie transferu, da timer od razu.
    fn deadline(&self, drawn: Instant) -> Option<Instant> {
        match self.power {
            Power::Off => None,
            Power::Settling(ready) => Some(ready),
            Power::On => Some(self.off_at.min(drawn + VBUS_POLL)),
        }
    }

    async fn draw(&mut self) {
        // Lewa połówka nie ma pinu ładowania: piorun oznacza zasilanie z USB.
        self.state.left.charging = embassy_nrf::pac::POWER.usbregstatus().read().vbusdetect();
        let frame = view::render(&self.state);

        let initialized = match &self.panel {
            Panel::Failed => return,
            Panel::Uninitialized => false,
            Panel::Showing(shown) if *shown == frame => return,
            Panel::Showing(_) => true,
        };

        self.panel = match self.send(&frame, initialized).await {
            Ok(()) => Panel::Showing(frame),
            Err(()) => Panel::Failed,
        };
    }

    /// TWIM istnieje tylko na czas transferu; po zwolnieniu piny są odłączone, więc nic nie
    /// zasila wyświetlacza przez SDA/SCL. Moduł ma własne rezystory podciągające.
    fn bus<'a>(&'a mut self, ram: &'a mut [u8]) -> Twim<'a> {
        let mut config = twim::Config::default();
        config.frequency = twim::Frequency::K400;
        Twim::new(
            self.twim.reborrow(),
            Irqs,
            self.sda.reborrow(),
            self.scl.reborrow(),
            config,
            ram,
        )
    }

    async fn display_off(&mut self) -> Result<(), ()> {
        let mut ram = [0; 2];
        let mut bus = self.bus(&mut ram);
        write(&mut bus, &[0x00, 0xAE]).await
    }

    /// Bez `initialized` najpierw inicjalizuje sterownik, a na końcu włącza panel.
    async fn send(&mut self, frame: &Frame, initialized: bool) -> Result<(), ()> {
        // EasyDMA nie czyta flasha: stąd embassy kopiuje stałe komendy do tego bufora.
        let mut ram = [0; 32];
        let mut bus = self.bus(&mut ram);

        if !initialized {
            #[rustfmt::skip]
            let init = [
                0x00, // dalej same komendy
                0xAE, 0xD5, 0x80, 0xD9, 0x6A, 0xDB, 0x20, 0x40, 0xD3, 0x00, 0xDA, 0x12,
                0xA8, 0x7F, 0xA0, 0xC8, 0xAD, 0x8B, 0x33, 0xA4, 0xA6,
            ];
            write(&mut bus, &init).await?;
            write(&mut bus, &[0x00, 0x81, CONTRAST]).await?;
        }
        let mut data = [0x40; 1 + view::COLUMNS];
        for (page, columns) in frame.0.iter().enumerate() {
            write(&mut bus, &[0x00, 0x00, 0x10, 0xB0 | page as u8]).await?;
            data[1..].copy_from_slice(columns);
            write(&mut bus, &data).await?;
        }
        if !initialized {
            write(&mut bus, &[0x00, 0xAF]).await?;
        }
        Ok(())
    }
}

async fn write(bus: &mut Twim<'_>, bytes: &[u8]) -> Result<(), ()> {
    match with_timeout(I2C_TIMEOUT, bus.write(ADDRESS, bytes)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(()),
    }
}

fn battery(status: BatteryStatus) -> Battery {
    match status {
        BatteryStatus::Available { charge_state, level } => Battery {
            level,
            charging: charge_state == ChargeState::Charging,
        },
        BatteryStatus::Unavailable => Battery::UNKNOWN,
    }
}

impl Processor for Glance {
    type Event = Event;

    /// Wymagane przez trait, nieużywane: `process_loop` czyta `self.events`.
    fn subscriber() -> impl EventSubscriber<Event = Event> {
        Events::new()
    }

    /// Tylko aktualizuje stan, bez czekania, żeby nie wstrzymywać nadawców zdarzeń.
    async fn process(&mut self, event: Event) {
        match event {
            Event::Connection(event) => {
                let status = event.0;
                let active = status.decide_active();
                self.state.output = if active == Some(ConnectionType::Usb) {
                    Output::Usb
                } else {
                    Output::Bluetooth {
                        profile: status.ble.profile,
                        connected: status.ble.state == BleState::Connected,
                    }
                };
                let link = (active, status.ble.profile, status.ble.state);
                if link != self.link {
                    self.link = link;
                    self.show();
                }
            }
            Event::RightConnected(event) => {
                if event.id == 0 && event.connected != self.state.right_connected {
                    self.state.right_connected = event.connected;
                    self.show();
                }
            }
            Event::RightBattery(event) => {
                if event.id == 0 {
                    self.state.right = battery(event.state.0);
                }
            }
            Event::LeftBattery(event) => self.state.left = battery(event.0),
            Event::Key(event) => self.on_key(event.pressed),
        }
    }

    /// Zdarzenia i jeden timer; przy zgaszonym ekranie tylko zdarzenia.
    async fn process_loop(&mut self) -> ! {
        loop {
            let drawn = self.update().await;
            match self.deadline(drawn) {
                Some(deadline) => {
                    // Po upływie czasu `update` sam sprawdzi, co zaszło.
                    let next = select(self.events.next_event(), Timer::at(deadline)).await;
                    if let Either::First(event) = next {
                        self.process(event).await;
                    }
                }
                None => {
                    let event = self.events.next_event().await;
                    self.process(event).await;
                }
            }
        }
    }
}

impl Runnable for Glance {
    async fn run(&mut self) -> ! {
        self.process_loop().await
    }
}
