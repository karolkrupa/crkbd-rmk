# crkbd-rmk

Firmware [RMK](https://github.com/rmk-rs/rmk) dla klawiatury Corne v3 (crkbd, 6 kolumn) na
nice!nano v2 (nRF52840): split po BLE, Vial po USB i BLE, status na lewym OLED-zie i deep sleep.

Kod i pełny opis (układ plików, sleep, ograniczenia): [`corne-rmk/`](corne-rmk/README.md).

## Budowanie

Potrzebne są [rustup](https://rustup.rs) i `cargo-make`. Kod C kompiluje `arm-none-eabi-gcc`,
a gdy go nie ma, `clang` (sprawdzane na macOS).

```sh
cargo install cargo-make
cd corne-rmk
cargo make uf2
```

Powstają `corne-rmk-central.uf2` (lewa połówka) i `corne-rmk-peripheral.uf2` (prawa).

## Wgrywanie

1. Kliknij dwa razy reset na połówce; pojawi się dysk USB.
2. Skopiuj na niego właściwy plik `.uf2`.
3. Powtórz dla drugiej połówki.

RMK zastępuje stos SoftDevice obecny w bootloaderze nice!nano. Żeby wrócić do firmware, które go
używa (np. ZMK), trzeba
[wgrać bootloader od nowa](https://nicekeyboards.com/docs/nice-nano/troubleshooting#my-nicenano-seems-to-be-acting-up-and-i-want-to-re-flash-the-bootloader).

Po nowej kompilacji RMK może skasować parowania i układ zapisany z Viala, więc najpierw zapisz
układ i wgraj obie połówki.

## Licencje

Kod tego repo: MIT lub Apache-2.0 ([`LICENSE-MIT`](LICENSE-MIT), [`LICENSE-APACHE`](LICENSE-APACHE)).

`corne-rmk/vendor/rmk/` to zmodyfikowana kopia RMK 0.9.0 na licencji MIT lub Apache-2.0
(pliki licencji w tym katalogu), zob. [`vendor/README.md`](corne-rmk/vendor/README.md).
