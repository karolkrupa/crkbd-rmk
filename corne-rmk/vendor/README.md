# vendor/rmk

Kopia crate'a `rmk` 0.9.0 z crates.io z dwiema łatkami.

## Vial tylko po USB

Łatka przeniesiona z [faboulaws/corne-rmk](https://github.com/faboulaws/corne-rmk).

**Po co:** RMK z Vialem wystawia po BLE dwie usługi HID (klawiatura i Vial). Według autora tamtego
repo macOS potrafi podpiąć się do tej od Viala: Bluetooth pokazuje „połączono", a klawisze nie działają.

**Co zmienione:**

- `src/ble/ble_server.rs`: `Server` nie rejestruje `vial_service`
- `src/ble/host/vial.rs`: obsługa Viala po BLE nic nie robi

Vial po USB działa bez zmian.

## Szybsze łączenie prawej połówki

**Po co:** lewa po 15 s bez odpowiedzi zapomina adres prawej i szuka jej od nowa, a wtedy nie
rozpoznaje rozgłaszania kierowanego (directed), od którego prawa zaczyna po starcie.

**Co zmienione:** `src/split/ble/peripheral.rs`: rozgłaszanie kierowane trwa 2 s zamiast 10 s.

## Powrót do czystego RMK

Żeby wrócić do czystego RMK, w `Cargo.toml` zamień
`path = "vendor/rmk"` na `version = "0.9"` i usuń ten katalog.
